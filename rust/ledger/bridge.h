/* SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 */
/* Inserted into the BUILD copy of src/cap_journal.h after struct cap_record. */
#include <stddef.h>
#include <stdint.h>

_Static_assert(sizeof(long) == 8 && sizeof(int) == 4,
               "ledger bridge requires the daemon LP64 ABI");
_Static_assert(sizeof(struct cap_record) == 376 &&
               offsetof(struct cap_record, before) == 320 &&
               offsetof(struct cap_record, previous) == 328 &&
               offsetof(struct cap_record, wanted) == 336 &&
               offsetof(struct cap_record, cpu) == 344 &&
               offsetof(struct cap_record, preparing) == 348 &&
               offsetof(struct cap_record, settle_until) == 352 &&
               offsetof(struct cap_record, dev) == 360 &&
               offsetof(struct cap_record, ino) == 368,
               "cap_record layout changed; review the Rust ABI");

extern int rs_ledger_record_parse(const char *, struct cap_record *);
extern const struct cap_record *rs_ledger_record_find(const struct cap_record *, int,
                                                      const char *);
extern int rs_ledger_in_window(long, long);
extern int rs_ledger_floor_allows(long, long, long, long *);
extern int rs_ledger_identity(const struct cap_record *, uint64_t, uint64_t, int);
extern int rs_ledger_write_preflight(const struct cap_record *, long, long, int,
                                     uint64_t, uint64_t, int, long, int);
extern int rs_ledger_cpu_masked(const struct cap_record *, long);
extern int rs_ledger_request_unresolved(const struct cap_record *, long, long);
extern int rs_ledger_observe(const struct cap_record *, long, int, long,
                             struct cap_record *);
extern int rs_ledger_apply_prepare(const char *, long, long, long, int, long,
                                   uint64_t, uint64_t, struct cap_record *);
extern int rs_ledger_apply_outcome(int, long, long);
extern int rs_ledger_is_floor(const struct cap_record *);
extern int rs_ledger_is_walt(const struct cap_record *);
extern int rs_ledger_restore_stage(const struct cap_record *);
extern int rs_ledger_restore_decision(const struct cap_record *, long, int, long, long);
extern int rs_ledger_restore_readback(const struct cap_record *, long, long);
extern int rs_ledger_restore_prepare(struct cap_record *);
