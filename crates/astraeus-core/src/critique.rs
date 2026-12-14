//! Terrain critique (F152, Free): plain, rule-based feedback on a terrain for Roblox play. No AI: every finding comes
//! from a measured value with a stated threshold (judgement values, not Roblox rules), so the user can see why.

use crate::document::Document;
use crate::heightfield::Heightfield;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Good,
    Note,
    Warn,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub level: Level,
    pub text: String,
}

/// Critique of `doc` with composite `comp` and resolved materials `mats` (one per sample); gameplay limits in degrees.
pub fn critique(doc: &Document, comp: &Heightfield, mats: &[u8], walk_deg: f32, hard_deg: f32) -> Vec<Finding> {
    let mut out = Vec::new();
    let mut say = |level, text: String| out.push(Finding { level, text });
    let [walk, _hard, blocked] = crate::ops::gameplay_slope_shares(comp, walk_deg, hard_deg);
    let pct = |v: f32| v * 100.0;
    if walk < 0.4 {
        say(Level::Warn, format!("Only {:.0}% of the terrain is walkable (≤ {walk_deg:.0}°): players will struggle to move around. Flatten paths or add terraces.", pct(walk)));
    } else {
        say(Level::Good, format!("{:.0}% of the terrain is walkable (≤ {walk_deg:.0}°).", pct(walk)));
    }
    if blocked > 0.25 {
        say(Level::Warn, format!("{:.0}% is steeper than {hard_deg:.0}° (blocked). Fine for walls of a map, but check that key areas connect.", pct(blocked)));
    }
    let stats = crate::ops::terrain_stats(comp, mats, doc.water_level);
    let relief = stats.max - stats.min;
    if relief < 8.0 {
        say(Level::Note, format!("The terrain is very flat ({relief:.1} studs of relief). Add hills or a few landmarks so players can find their way."));
    }
    let (_, spikes) = crate::ops::autofix_change(comp, 8.0, true, true);
    if !spikes.is_empty() {
        say(Level::Warn, format!("{} single-sample spike(s), pit(s) or border jump(s) over 8 studs: they look like glitches in Roblox. Shape › Auto-fix removes them.", spikes.len()));
    }
    if let Some(&(m, share)) = stats.materials.first() {
        let name = crate::material::Material::from_index(m).map_or("one material", |m| m.display_name());
        if share > 0.85 {
            say(Level::Note, format!("{:.0}% of the ground is {name}: add material rules (rock on slopes, sand at shores) for variety.", share * 100.0));
        } else if stats.materials.len() >= 3 {
            say(Level::Good, format!("Good material variety ({} materials in use).", stats.materials.len()));
        }
    }
    if doc.water_level.is_some() {
        if stats.below_water > 0.8 {
            say(Level::Warn, format!("{:.0}% of the terrain is under the sea: little land is left to play on.", pct(stats.below_water)));
        } else if stats.below_water > 0.0 {
            say(Level::Good, format!("Sea covers {:.0}% of the terrain.", pct(stats.below_water)));
        }
    }
    let steep: usize = doc.splines.iter().filter(|s| s.kind.grades()).map(|s| s.diagnostics(Some(&doc.spec)).count(crate::spline::IssueKind::SteepGrade)).sum();
    if steep > 0 {
        say(Level::Warn, format!("{steep} road or path segment(s) are steeper than their max grade (Roads & Rivers shows them in red; Auto-flatten fits the profile)."));
    }
    if doc.markers.iter().all(|m| m.kind != crate::markers::MarkerKind::Spawn) {
        say(Level::Note, "No spawn marker: Objects › Markers can mark where players start (exported for the Link plugin).".to_string());
    }
    out.sort_by_key(|f| std::cmp::Reverse(f.level));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heightfield::TerrainSpec;

    #[test]
    fn critique_flags_flat_spiky_monotone_terrain() {
        let s = TerrainSpec::from_footprint(64.0, 64.0, 4.0).unwrap(); // 16 × 16
        let mut hs = vec![1.0f32; 256];
        hs[8 * 16 + 8] = 40.0; // one spike
        let h = Heightfield::from_raw(s, hs).unwrap();
        let d = Document::from_base(&h);
        let f = critique(&d, &h, &[3u8; 256], 35.0, 55.0);
        let has = |w: &str| f.iter().any(|x| x.text.contains(w));
        assert!(has("spike") && has("ground is") && has("No spawn marker"), "{f:#?}");
        assert_eq!(f[0].level, Level::Warn, "warnings first");
        assert!(f.iter().any(|x| x.level == Level::Good && x.text.contains("walkable")));
    }
}
