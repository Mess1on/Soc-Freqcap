// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Balanced targets in kHz, never direct node writes. No guessed chip aliases.
use sf_device::Policy;

/// Accept exact platform names, not a prefix match on a newer chip. A
/// marketing name may be unrecognized while the board still identifies it.
pub(super) fn identify(properties: [String; 3]) -> String {
    for raw in properties {
        let name=raw.trim().to_ascii_lowercase();
        if balanced(&name).is_some() {return name;}
        for part in name.split([',',' ','\t']) {
            if balanced(part).is_some() {return part.to_owned();}
            if matches!(part,"sm8250"|"mt6995"|"kona"|"msmnile") {return String::new();}
        }
    }
    String::new()
}

fn balanced(soc: &str) -> Option<[i64; 2]> {
    Some(match soc {
        "sm8350" | "lahaina" => [2_380_800, 1_996_800],
        "sm8450" | "waipio" => [2_169_600, 1_996_800],
        "sm8475" | "cape" | "sm7475" | "ukee" => [2_707_200, 2_496_000],
        "sm8550" | "kalama" => [2_592_000, 2_457_600],
        "sm7675" | "sm8635" | "cliffs" => [2_457_600, 2_361_600],
        "sm7750" | "kera" => [2_496_000, 2_400_000],
        "sm8650" | "pineapple" | "sm8735" | "tuna" => [2_630_400, 2_630_400],
        "sm8750" | "sun" => [2_841_600, 1_996_800],
        "sm8845" | "alor" => [3_091_200, 2_841_600],
        "sm8850" | "canoe" => [2_880_000, 1_996_800],
        "sm8975" | "art" => [2_880_000, 1_958_400],
        "mt6891" | "mt6893" => [2_463_000, 2_200_000],
        "mt6895" => [2_650_000, 2_450_000],
        "mt6897" => [2_660_000, 2_400_000],
        "mt6899" => [2_800_000, 2_400_000],
        "mt6983" | "mt6985" | "mt6989" => [2_600_000, 2_400_000],
        "mt6991" | "mt6993" => [2_600_000, 2_200_000],
        "o1_asic" | "xring o1" => [2_678_400, 2_592_000],
        "gs301" | "zuma" | "s5p9865" => [2_049_000, 1_572_000],
        "snapdragon-431" => [2_500_000, 2_300_000],
        _ => return None,
    })
}

/// Resolve once per session. Only the highest two distinct performance classes
/// have numerical targets. Other classes keep the single-neighbor fallback.
pub(super) fn targets(policies:&[Policy], soc:&str) -> [Option<i64>;16] {
    let mut out=[None;16];
    let Some(pair)=balanced(soc) else {return out};
    let mut tops=policies.iter().map(|p|p.hw_max).collect::<Vec<_>>();
    tops.sort_unstable_by(|a,b| b.cmp(a));
    tops.dedup();
    for (i,p) in policies.iter().enumerate().take(16) {
        let Some(rank)=tops.iter().take(2).position(|&n|n==p.hw_max) else {continue};
        // Stop at or above the soft reference. Crossing a gap is not allowed.
        out[i]=p.frequencies.iter().copied().find(|v| *v>=pair[rank] && !p.boost.contains(v));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_model_or_verified_board_only() {
        let resolve=|model:&str,board:&str| identify([model.into(),board.into(),String::new()]);
        assert_eq!(resolve("Qualcomm SM8750","sun"),"sm8750");
        assert_eq!(resolve("XRing O1",""),"xring o1");
        assert_eq!(resolve("Tensor G3","ZUMA"),"zuma");
        assert_eq!(balanced(&resolve("SM7475","ukee")),balanced("cape"));
        assert_eq!(resolve("mt6995","mt6993"),"");
        assert_eq!(resolve("SM87500",""),"");
    }
    #[test]
    fn real_domains_not_cpu_numbers_or_fabricated_bins() {
        let make=|id,top|Policy{id,members:1<<id,tier:0,hw_min:500_000,hw_max:top,opps:String::new(),
            frequencies:vec![500_000,2_000_000,2_900_000,top],boost:vec![]};
        let policies=[make(7,4_320_000),make(0,3_532_800),make(3,3_532_800)];
        assert_eq!(&targets(&policies,"sm8750")[..3],&[Some(2_900_000),Some(2_000_000),Some(2_000_000)]);
        assert_eq!(targets(&policies,"sun"),targets(&policies,"sm8750"));
        assert_eq!(targets(&policies,"unknown"),[None;16]);
        assert_eq!(balanced("mt6995"),None);
        assert_eq!(balanced("mt6993"),Some([2_600_000,2_200_000]));
    }
}
