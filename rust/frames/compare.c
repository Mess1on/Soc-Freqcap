// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
// Build with the original src/ header, never the wired copy.
#include <stdio.h>
#include "fas_plan.h"

extern int rs_fas_uint(const char **, int64_t *);
extern int rs_fas_value(const char *, int64_t *);
extern int rs_fas_pkg(const char *);
extern int rs_fas_excluded(char *, const char *);
extern int rs_fas_decode(struct fas_ring *, char *, int64_t, struct fas_batch *);
extern int rs_fas_band(const struct fas_cadence *, int64_t);
extern struct fas_goal rs_fas_goals_for(int, int64_t, const struct fas_tuning *);
extern int rs_fas_learn(struct fas_cadence *, const struct fas_batch *, int64_t, int);
extern struct fas_stats rs_fas_measure(const struct fas_epoch *);
extern int rs_fas_compare_dt(const void *, const void *);
extern int rs_fas_correct(struct fas_correction *, const struct fas_batch *, struct fas_goal);
extern int rs_fas_evaluate(struct fas_epoch *, const struct fas_batch *, struct fas_goal, int, struct fas_stats *);
extern int rs_fas_table(char *, long *, int);
extern long rs_fas_neighbor(char *, char *, long, long);

#define LEN(a) (sizeof(a) / sizeof((a)[0]))
#define EACH(i,a) for (size_t i = 0; i < LEN(a); ++i)
#define SAME(a,b) (!memcmp((a), (b), sizeof(a)))
#define CHECK(expr) do { \
    ++checks; \
    if (!(expr) && ++errors <= 12) \
        fprintf(stderr, "frames: check %u, line %d: %s\n", checks, __LINE__, #expr); \
} while (0)
static unsigned checks, errors, windows[4];
static const int rates[] = {24,25,30,40,45,48,50,60,72,75,80,90,96,100,120,144,165,180,200,240};
static const int64_t periods[] = {999999,1000000,2999999,3000000,4166667,8333333,10000000,
                                  16666667,41666666,100000000,100000001};

static void goal(int f, int64_t p, const struct fas_tuning *t) {
    struct fas_goal a = fas_goals_for(f,p,t), b = rs_fas_goals_for(f,p,t);
    CHECK(a.avg == b.avg && a.low == b.low);
}
static void goals(void) {
    const int lows[] = {-1,0,1,4,5,48,102,240,241};
    struct fas_tuning t = fas_defaults;
    goal(60,8333333,NULL);
    for (int f=23; f<=241; ++f) {
        for (int m=-1; m<=31; ++m) for (int trim=-51; trim<=11; ++trim) {
            t.margin_x10=m; t.trim_pm=trim; t.low_fps=0;
            goal(f,8333333,&t);
        }
        t=fas_defaults;
        EACH(p,periods) EACH(i,lows) {
            t.low_fps=lows[i];
            goal(f,periods[p],&t);
        }
    }
}

static int same_stats(struct fas_stats a, struct fas_stats b) {
    return a.count==b.count && a.avg==b.avg && a.low==b.low;
}
static void learn(struct fas_cadence *a, struct fas_cadence *b,
                  const struct fas_batch *data, int64_t p, int held) {
    int x=fas_learn(a,data,p,held), y=rs_fas_learn(b,data,p,held);
    CHECK(x==y && a->fps==b->fps && a->candidate==b->candidate && a->votes==b->votes &&
          a->n==b->n && a->faster==b->faster && a->span==b->span &&
          a->vote_span==b->vote_span && SAME(a->dt,b->dt));
}
static void correct(struct fas_correction *a, struct fas_correction *b,
                    const struct fas_batch *data, struct fas_goal g) {
    int x=fas_correct(a,data,g), y=rs_fas_correct(b,data,g);
    CHECK(x==y && a->n==b->n && a->span==b->span && SAME(a->dt,b->dt));
}
static int evaluate(struct fas_epoch *a, struct fas_epoch *b,
                    const struct fas_batch *data, struct fas_goal g, int limited) {
    struct fas_stats u={-77,3.25,-10.5}, v=u;
    int x=fas_evaluate(a,data,g,limited,&u), y=rs_fas_evaluate(b,data,g,limited,&v);
    ++windows[x];
    CHECK(x==y && same_stats(u,v) && a->n==b->n && a->short_n==b->short_n &&
          a->late==b->late && a->misses==b->misses && a->span==b->span &&
          a->short_span==b->short_span && SAME(a->dt,b->dt));
    return x;
}

static void rates_and_trials(void) {
    EACH(i,rates) {
        int f=rates[i];
        int64_t period=1000000000LL/f;
        struct fas_batch d={.n=1};
        struct fas_cadence a={0},b={0};
        struct fas_epoch e={0},h={0};
        struct fas_correction c={0},q={0};
        struct fas_goal g=fas_goals_for(f,period,&fas_defaults);
        for (int j=0; j<10*f; ++j) {
            d.dt[0]=(j+1)*1000000000LL/f-j*1000000000LL/f;
            int had=a.fps;
            learn(&a,&b,&d,period,0);
            if (had) {
                correct(&c,&q,&d,g);
                evaluate(&e,&h,&d,g,0);
            }
        }
        CHECK(a.fps==f && b.fps==f);
    }
    const int64_t p=8333333;
    for (int mode=0; mode<9; ++mode) {
        struct fas_batch d={.n=36};
        struct fas_cadence a={0},b;
        if (mode==1 || mode==2) a.fps=60;
        if (mode==3) a.fps=120;
        if (mode==4) { a.fps=60; d.n=44; }
        if (mode>=5 || mode==3) d.n=60;
        b=a;
        struct fas_cadence sample={.n=d.n};
        for (int j=0; j<d.n; ++j) {
            int64_t dt=(1+(j%3==2))*p;
            if (mode==3 || mode==5) dt=16683350;
            if (mode==4) dt=(1+(j%11==10))*p;
            if (mode==6) dt=(1+(j>=40))*p;
            if (mode==7) dt=11111111;
            if (mode==8) dt=j%2 ? 25000000 : 8333334;
            sample.dt[j]=d.dt[j]=dt;
            sample.span+=dt;
        }
        EACH(k,periods) CHECK(fas_band(&sample,periods[k])==rs_fas_band(&sample,periods[k]));
        for (int j=0; j<8; ++j) learn(&a,&b,&d,p,mode==2 || mode==3);
    }
}

static void feedback(void) {
    for (int mode=0; mode<10; ++mode) {
        struct fas_epoch a={0}, b={0};
        struct fas_correction x={0}, y={0};
        struct fas_goal g={mode==0 ? 59 : 59.06,48};
        struct fas_batch d={.n=60};
        if (mode==2) g=(struct fas_goal){0}; // observe
        if (mode==3) d.n=18;
        if (mode>=4 && mode<=6) { d.n=15; g=(struct fas_goal){98.33333333333333,80}; }
        for (int j=0; j<45; ++j) {
            for (int i=0; i<d.n; ++i) {
                int64_t dt=16940539;
                if (mode==3) dt=30000000;
                if (mode==4) dt=i==0 && j%2 ? 80000000 : 10000000;
                if (mode==5) dt=i<2 ? 13000000 : 9600000;
                if (mode==6) dt=10700000;
                if (mode==7) dt=250*FAS_MS;
                if (mode==8) dt=FAS_MS;
                if (mode==9) dt=i==0 && j==0 ? 66666667 : 16666667;
                d.dt[i]=dt;
            }
            correct(&x,&y,&d,g);
            if (evaluate(&a,&b,&d,g,mode==3)==FAS_BAIL) break;
        }
    }
    struct fas_epoch e={0};
    for (int n=-1; n<=FAS_WINDOW+1; ++n) {
        if (n>0 && n<=FAS_WINDOW) {
            e.dt[n-1]=(n%7==0 ? 50 : 12)*FAS_MS + (n*317)%3079;
            e.span+=e.dt[n-1];
        }
        e.n=n;
        CHECK(same_stats(fas_measure(&e),rs_fas_measure(&e)));
    }
    int64_t times[]={INT64_MIN,0,1,INT64_MAX};
    EACH(i,times) EACH(j,times)
        CHECK(fas_compare_dt(&times[i],&times[j])==rs_fas_compare_dt(&times[i],&times[j]));
}

static void invalid(void) {
    int counts[]={-1,0,1,2,7,8,127,128,129};
    int64_t dt[]={999999,1000000,10000000,250000000,250000001};
    struct fas_goal g={60,48};
    EACH(i,counts) EACH(j,dt) for (int k=-1;k<=1;++k) {
        struct fas_batch d={.n=counts[i]};
        for (int m=0;m<FAS_BATCH;m++) d.dt[m]=m==1 ? dt[j] : 10000000;
        int n=k==1 ? 319 : k;
        struct fas_cadence a={.n=n},b=a;
        struct fas_correction c={.n=n},q=c;
        struct fas_epoch e={.n=k==1 ? FAS_WINDOW-1 : k},h=e;
        learn(&a,&b,NULL,8333333,0);
        correct(&c,&q,NULL,g);
        learn(&a,&b,&d,8333333,0);
        correct(&c,&q,&d,g);
        evaluate(&e,&h,&d,g,1);
    }
}

static void decode(struct fas_ring *a, struct fas_ring *b, const char *s, int64_t now) {
    struct fas_batch x={.n=-3,.dt={-11,-22}},y=x;
    char left[8192], right[8192];
    int i=fas_decode(a,strcpy(left,s),now,&x);
    int j=rs_fas_decode(b,strcpy(right,s),now,&y);
    CHECK(i==j && a->anchor==b->anchor && a->period==b->period && x.n==y.n &&
          SAME(x.dt,y.dt) && !memcmp(left,right,strlen(s)+1));
}
static void latency(void) {
    struct fas_ring a={0},b={0};
    const char *cases[]={"", " \t\n\r\n", "999999", "100000001", "8333333\n1 0 0",
        "8333333\n1 1950000000 0\n1 1966666667 0\n",
        "\n\t8333333\r\n\n0 1966666667 0\n0 1966666667 2\n0 1983333334 2\n0 2000000000 0\n",
        "8333333\n0 2000000000 2\n", "16666667\n0 2000000000 2\n",
        "8333333\n0 2000000001 2\n", "8333333\n0 1000000000 2\n",
        "8333333\n0 9223372036854775807 2\n", "8333333\n0 9223372036854775808 2\n",
        "8333333\n0 2000000000 2\n1 1000000000 2\n", "8333333\n0 1999999999\n",
        "8333333\n1 1999999999 1 2\n", "8333333\n1\v1999999999 1\n",
        "8333333\n0 2000000000 2\n1 0 2\n1 2016666667 2\n",
        "8333333\n0 2000000000 2\n0 2016666667 2\n0 2016666668 2\n"};
    EACH(i,cases) decode(&a,&b,cases[i],i>=LEN(cases)-2 ? 2020000000 : 2000000000);
    char data[8192]="10000000\n";
    for (int n=1; n<=129; ++n) {
        int now=10000000*n;
        snprintf(data+strlen(data),64,"0 %d 0\n",now);
        a=b=(struct fas_ring){10000000,10000000};
        decode(&a,&b,data,now);
    }
}

static void parsing(void) {
    const char *numbers[]={"", " 1", "0", "-1", "+2", "01", "123k", "123\t456", "\xff",
                            "9223372036854775807", "9223372036854775808", "999999999999999999999"};
    EACH(i,numbers) {
        const char *a=numbers[i], *b=a;
        int64_t x=-37,y=-37;
        int u=fas_uint(&a,&x), v=rs_fas_uint(&b,&y);
        CHECK(u==v && x==y && a==b);
        x=y=-37;
        u=fas_value(numbers[i],&x); v=rs_fas_value(numbers[i],&y);
        CHECK(u==v && x==y);
    }
    char a[8192],b[8192],data[8192]="";
    const char *names[]={"", "a.b", "c.d\n", "a.b\nc.d\n", "a.b\na.b\n", "a._b\n", "a.b\r\n",
                         "a.b\n\n", "1.a\n", "a.\xff\n", "A.b_C23"};
    CHECK(fas_pkg(NULL)==rs_fas_pkg(NULL));
    EACH(i,names) {
        CHECK(fas_pkg(names[i])==rs_fas_pkg(names[i]));
        int x=fas_excluded(strcpy(a,names[i]),"a.b"), y=rs_fas_excluded(strcpy(b,names[i]),"a.b");
        CHECK(x==y && !memcmp(a,b,strlen(names[i])+1));
    }
    for (int i=0;i<513;i++) {
        snprintf(data+strlen(data),32,"a.g%d\n",i);
        if (i>=510) {
            int x=fas_excluded(strcpy(a,data),"a.g1"), y=rs_fas_excluded(strcpy(b,data),"a.g1");
            CHECK(x==y && !memcmp(a,b,strlen(data)+1));
        }
    }
    const char *tables[]={"", "  \t\r", "1000 999", "1800000 2000000 1900000 1800000", "1700000 2000000",
                         "1699999 2000000", "2600000 3000000", "2599999 3000000", "1800000x 2000000",
                         "10000000\n10000001", " 2000000\n\n 1800000\r\t", "1900000", "2000000"};
    EACH(i,tables) {
        for (int k=-1;k<=5;++k) {
            long x[8]={0},y[8]={0};
            int u=fas_table(strcpy(a,tables[i]),x,k), v=rs_fas_table(strcpy(b,tables[i]),y,k);
            CHECK(u==v && SAME(x,y) && !memcmp(a,b,strlen(tables[i])+1));
        }
        EACH(j,tables) for (long base=2000000; base<=3000000; base+=1000000) {
            char boost[128], extra[128];
            long x=fas_neighbor(strcpy(a,tables[i]),strcpy(boost,tables[j]),1000000,base);
            long y=rs_fas_neighbor(strcpy(b,tables[i]),strcpy(extra,tables[j]),1000000,base);
            CHECK(x==y && !memcmp(a,b,strlen(tables[i])+1) && !memcmp(boost,extra,strlen(tables[j])+1));
        }
    }
}

int main(void) {
    goals(); rates_and_trials(); feedback(); invalid(); latency(); parsing();
    EACH(i,windows) CHECK(windows[i]!=0);
    printf("frames: checks=%u errors=%u collect=%u pass=%u miss=%u bail=%u\n",
           checks,errors,windows[0],windows[1],windows[2],windows[3]);
    return errors!=0;
}
