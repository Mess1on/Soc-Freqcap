"""Account, session, and quota storage. No network calls occur in transactions."""
import hashlib
import hmac
import secrets
import sqlite3
import time
from contextlib import contextmanager
from datetime import datetime, timedelta, timezone

LIMIT, LEASE_S, SESSION_S = 3, 120, 30 * 86400
AI_DAY_LIMIT = 1_000_000
BEIJING = timezone(timedelta(hours=8))
PBKDF2_ROUNDS = 600_000


class ApiError(Exception):
    def __init__(self, status, code, message, quota=None, retry=None):
        super().__init__(code)
        self.status, self.code, self.message = status, code, message
        self.quota, self.retry = quota, retry


def unauthorized(code="UNAUTHORIZED"):
    return ApiError(401, code, "Invalid credentials or session.")


def password_hash(password, salt):
    return hashlib.pbkdf2_hmac("sha256", password.encode("utf-8"), salt, PBKDF2_ROUNDS)


def digest(text):
    return hashlib.sha256(text.encode("ascii")).digest()


def calendar(now):
    midnight = datetime.fromtimestamp(now, BEIJING).replace(hour=0, minute=0, second=0, microsecond=0)
    reset = midnight + timedelta(days=1)
    return midnight.date().isoformat(), reset


TOKEN_HOLD_COLUMN = f"token_hold INTEGER NOT NULL DEFAULT 0 CHECK (token_hold BETWEEN 0 AND {AI_DAY_LIMIT})"
SCHEMA = f"""
CREATE TABLE IF NOT EXISTS accounts (
    id INTEGER PRIMARY KEY, username TEXT NOT NULL UNIQUE,
    salt BLOB NOT NULL, password_hash BLOB NOT NULL
);
CREATE TABLE IF NOT EXISTS sessions (
    token_hash BLOB PRIMARY KEY NOT NULL, account_id INTEGER NOT NULL REFERENCES accounts(id),
    expires INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS session_expiry ON sessions(expires);
CREATE TABLE IF NOT EXISTS throttle (
    bucket TEXT PRIMARY KEY NOT NULL, until INTEGER NOT NULL, attempts INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS throttle_expiry ON throttle(until);
CREATE TABLE IF NOT EXISTS ai_requests (
    account_id INTEGER NOT NULL REFERENCES accounts(id), request_id TEXT NOT NULL,
    payload_hash BLOB NOT NULL, day TEXT NOT NULL, lease TEXT, expires INTEGER NOT NULL,
    result TEXT, {TOKEN_HOLD_COLUMN}, PRIMARY KEY(account_id, request_id),
    CHECK ((lease IS NULL AND expires = 0) OR (lease IS NOT NULL AND expires > 0 AND result IS NULL))
);
CREATE INDEX IF NOT EXISTS ai_pending ON ai_requests(account_id, day, expires) WHERE result IS NULL;
CREATE INDEX IF NOT EXISTS ai_completed ON ai_requests(account_id, day) WHERE result IS NOT NULL;
CREATE TABLE IF NOT EXISTS ai_token_days (
    day TEXT PRIMARY KEY NOT NULL,
    debited INTEGER NOT NULL CHECK (debited BETWEEN 0 AND {AI_DAY_LIMIT})
);
"""


class Store:
    def __init__(self, path, clock=time.time):
        self.path, self.clock = path, clock
        with self.db() as db:
            if db.execute("PRAGMA journal_mode=WAL").fetchone()[0] != "wal":
                raise RuntimeError("SQLite WAL is required")
        with self.db(True) as db:
            for statement in SCHEMA.split(";"):
                if statement.strip():
                    db.execute(statement)
            if not any(row[1] == "token_hold" for row in db.execute("PRAGMA table_info(ai_requests)")):
                db.execute(f"ALTER TABLE ai_requests ADD COLUMN {TOKEN_HOLD_COLUMN}")

    @contextmanager
    def db(self, write=False):
        db = sqlite3.connect(self.path, isolation_level=None, timeout=3)
        try:
            db.execute("PRAGMA foreign_keys=ON")
            if write:
                db.execute("PRAGMA synchronous=FULL")
                db.execute("BEGIN IMMEDIATE")
            yield db
            if write:
                db.commit()
        finally:
            db.close()  # Rolls back an uncommitted transaction after any exception.

    def ready(self):
        with self.db() as db:
            db.execute("SELECT id FROM accounts LIMIT 1").fetchone()

    def throttle(self, action, peer, username):
        # Atomic admission counters, not account lockouts. No per-name row on an IP/global reject.
        ip_limit, global_limit = (30, 240) if action == "login" else (5, 40)
        limits = [("global", global_limit), ("ip:" + peer, ip_limit)]
        if action == "login":
            limits.append(("name:" + username, 8))
        with self.db(True) as db:
            now = int(self.clock())
            db.execute("DELETE FROM throttle WHERE until <= ?", (now,))
            buckets = [(action + ":" + digest(name).hex(), limit) for name, limit in limits]
            for key, limit in buckets:
                row = db.execute("SELECT until,attempts FROM throttle WHERE bucket=?", (key,)).fetchone()
                if row and row[1] >= limit:
                    raise ApiError(429, "AUTH_RATE_LIMITED", "Too many attempts. Try again later.",
                                   retry=row[0] - now)
            db.executemany("INSERT INTO throttle VALUES (?, ?, 1) ON CONFLICT(bucket) "
                           "DO UPDATE SET attempts=attempts+1", [(k, now + 600) for k, _ in buckets])

    def register(self, username, password):
        salt = secrets.token_bytes(16)
        hashed = password_hash(password, salt)
        with self.db(True) as db:
            row = db.execute("INSERT INTO accounts(username,salt,password_hash) VALUES (?,?,?) "
                             "ON CONFLICT(username) DO NOTHING", (username, salt, hashed))
            if row.rowcount != 1:
                raise ApiError(409, "USERNAME_TAKEN", "Username is not available.")
            return self.new_session(db, row.lastrowid)

    def login(self, username, password):
        with self.db() as db:
            row = db.execute("SELECT id,salt,password_hash FROM accounts WHERE username=?",
                             (username,)).fetchone()
        # Same KDF work for nonexistent accounts, no password comparison before hashing.
        salt, expected = (row[1], row[2]) if row else (bytes(16), bytes(32))
        matches = hmac.compare_digest(password_hash(password, salt), expected)
        if row is None or not matches:
            raise unauthorized("INVALID_CREDENTIALS")
        with self.db(True) as db:
            return self.new_session(db, row[0])

    def new_session(self, db, account):
        now = int(self.clock())
        token = secrets.token_urlsafe(32)
        db.execute("DELETE FROM sessions WHERE expires <= ?", (now,))
        db.execute("INSERT INTO sessions VALUES (?,?,?)", (digest(token), account, now + SESSION_S))
        return token, self.quota(db, account, now)

    def authenticate(self, token):
        with self.db() as db:
            row = db.execute("SELECT a.id,a.username FROM sessions s JOIN accounts a ON a.id=s.account_id "
                             "WHERE s.token_hash=? AND s.expires>?", (digest(token), self.clock())).fetchone()
        if row is None:
            raise unauthorized()
        return row

    def logout(self, token):
        with self.db(True) as db:
            db.execute("DELETE FROM sessions WHERE token_hash=?", (digest(token),))

    def usage(self, db, account, now):
        day, reset = calendar(now)
        # One read snapshot: a lease can't change between the completed and pending counts.
        used, held, next_expiry = db.execute(
            "SELECT (SELECT COUNT(*) FROM ai_requests WHERE account_id=? AND day=? AND result IS NOT NULL), "
            "COUNT(*), MIN(expires) FROM ai_requests WHERE account_id=? AND day=? AND result IS NULL AND expires>?",
            (account, day, account, day, now)).fetchone()
        return {"limit": LIMIT, "used": used, "remaining": LIMIT - used, "day": day,
                "resetAt": reset.isoformat()}, held, next_expiry, int(reset.timestamp())

    def quota(self, db, account, now):
        return self.usage(db, account, now)[0]

    def current_quota(self, account):
        with self.db() as db:
            return self.quota(db, account, int(self.clock()))

    def reserve(self, account, request_id, fingerprint, token_hold):
        # None means disabled; cached successes are still returned with current quota.
        if token_hold is not None and (type(token_hold) is not int or not 1 <= token_hold <= AI_DAY_LIMIT):
            raise ValueError("invalid token reservation")
        with self.db(True) as db:
            now = int(self.clock())
            quota, held, expiry, reset = self.usage(db, account, now)
            row = db.execute("SELECT payload_hash,expires,result FROM ai_requests "
                             "WHERE account_id=? AND request_id=?", (account, request_id)).fetchone()
            if row:
                if not hmac.compare_digest(row[0], fingerprint):
                    raise ApiError(409, "REQUEST_ID_CONFLICT", "Request ID was used for another payload.", quota)
                if row[2] is not None:
                    return None, row[2], quota
                if row[1] > now:
                    raise ApiError(409, "REQUEST_IN_PROGRESS", "This request is still in progress.", quota, 2)
            if token_hold is None:
                raise ApiError(503, "AI_UNAVAILABLE", "AI is not configured.", quota)
            self.check_capacity(quota, held, expiry, reset, now)
            debit = db.execute("INSERT INTO ai_token_days VALUES (?,?) ON CONFLICT(day) DO UPDATE SET "
                               "debited=debited+excluded.debited WHERE debited<=?",
                               (quota["day"], token_hold, AI_DAY_LIMIT - token_hold))
            if debit.rowcount != 1:
                raise ApiError(429, "AI_DAILY_BUDGET", "The site's daily AI token budget is exhausted.",
                               quota, reset - now)
            # Inactive failed IDs are retained for 24 hours; successes are kept for replay.
            db.execute("DELETE FROM ai_requests WHERE account_id=? AND result IS NULL AND expires<=? "
                       "AND day<?", (account, now, calendar(now - 86400)[0]))
            key = "ai:" + str(account)
            row = db.execute("SELECT until,attempts FROM throttle WHERE bucket=?", (key,)).fetchone()
            if row and row[0] > now and row[1] >= 12:
                raise ApiError(429, "AI_RATE_LIMITED", "Too many AI attempts. Try again later.", quota, row[0] - now)
            db.execute("INSERT INTO throttle VALUES (?, ?, 1) ON CONFLICT(bucket) DO UPDATE SET "
                       "until=CASE WHEN until<=? THEN excluded.until ELSE until END, "
                       "attempts=CASE WHEN until<=? THEN 1 ELSE attempts+1 END", (key, now + 60, now, now))
            lease = secrets.token_hex(16)
            # Replacing a stale lease never refunds its debit: it may have reached the provider.
            db.execute("INSERT INTO ai_requests(account_id,request_id,payload_hash,day,lease,expires,token_hold) "
                       "VALUES (?,?,?,?,?,?,?) ON CONFLICT(account_id,request_id) DO UPDATE SET day=excluded.day, "
                       "lease=excluded.lease, expires=excluded.expires, token_hold=excluded.token_hold",
                       (account, request_id, fingerprint, quota["day"], lease, now + LEASE_S, token_hold))
            return lease, None, quota

    @staticmethod
    def check_capacity(quota, held, expiry, reset, now):
        if quota["remaining"] == 0:
            raise ApiError(429, "QUOTA_EXHAUSTED", "Today's AI quota is exhausted.", quota, reset - now)
        if quota["remaining"] <= held:
            raise ApiError(429, "QUOTA_RESERVED", "Available AI slots are in progress.", quota,
                           max(1, min(2, expiry - now, reset - now)))

    @staticmethod
    def settle(db, day, token_hold, total_tokens):
        # Never refund an unknown charge. The provider adapter alone may certify zero/no send.
        if type(total_tokens) is int and 0 <= total_tokens < token_hold:
            refund = db.execute("UPDATE ai_token_days SET debited=debited-? WHERE day=?",
                                (token_hold - total_tokens, day))
            if refund.rowcount != 1:
                raise sqlite3.DatabaseError("missing token debit")

    def finish(self, account, request_id, lease, result, total_tokens):
        with self.db(True) as db:
            now = int(self.clock())
            quota, held, expiry, reset = self.usage(db, account, now)
            row = db.execute("SELECT day,token_hold FROM ai_requests WHERE account_id=? AND request_id=? "
                             "AND lease=? AND expires>?", (account, request_id, lease, now)).fetchone()
            if row is None:
                raise ApiError(409, "RESERVATION_EXPIRED", "Request lease expired. Retry the same request ID.", quota)
            day, token_hold = row
            if type(total_tokens) is not int or not 1 <= total_tokens <= token_hold:
                raise ApiError(502, "AI_INVALID_RESPONSE", "AI provider returned invalid token usage.", quota)
            # Tokens are charged on admission; account slots are charged on completion.
            if day != quota["day"]:
                self.check_capacity(quota, held, expiry, reset, now)
            self.settle(db, day, token_hold, total_tokens)
            db.execute("UPDATE ai_requests SET day=?, lease=NULL, expires=0, result=?, token_hold=0 "
                       "WHERE account_id=? AND request_id=? AND lease=?",
                       (quota["day"], result, account, request_id, lease))
            return self.quota(db, account, now)

    def release(self, account, request_id, lease, total_tokens=None):
        with self.db(True) as db:
            now = int(self.clock())
            row = db.execute("SELECT day,expires,token_hold FROM ai_requests WHERE account_id=? "
                             "AND request_id=? AND lease=?", (account, request_id, lease)).fetchone()
            if row is not None:
                day, expires, token_hold = row
                if expires > now:
                    self.settle(db, day, token_hold, total_tokens)
                db.execute("UPDATE ai_requests SET lease=NULL, expires=0, token_hold=0 "
                           "WHERE account_id=? AND request_id=? AND lease=?", (account, request_id, lease))
            return self.quota(db, account, now)
