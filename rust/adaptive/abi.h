/* SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 */
/* Included after adapt.h. Rust borrows *a exclusively and *c read-only;
 * provide non-null, initialized, independent objects for each call. */
_Static_assert(PSI_TAU == 600, "adaptive time constant changed");
_Static_assert(sizeof(int) == 4 && _Alignof(int) == 4, "unsupported int ABI");
_Static_assert(sizeof(struct adapt_cfg) == 80 && _Alignof(struct adapt_cfg) == 4,
               "adaptive configuration ABI changed");
_Static_assert(sizeof(struct adapt) == 84 && _Alignof(struct adapt) == 4,
               "adaptive state ABI changed");

extern int rs_ad_batt_cut_pct(int capacity, int charging, const struct adapt_cfg *c);
extern void rs_ad_step_thermal(struct adapt *a, const struct adapt_cfg *c, int temp_m);
extern void rs_ad_step_psi(struct adapt *a, const struct adapt_cfg *c, int stall,
                           int dt, int allow_base);
extern void rs_ad_apply_cap(struct adapt *a, const struct adapt_cfg *c, int stall,
                            int temp_m, int charging, int capacity, int now, int dt,
                            int allow_base);
extern void rs_ad_cancel(struct adapt *a);
