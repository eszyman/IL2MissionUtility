//! field_convert.rs — turn a harvested airfield into the side it is used for
//!
//! Harvested fields often carry the other side's objects: K-49 Yangsu-ri
//! harvested from the game is listed for the DPRK, but every truck, bomb rack
//! and fuel stack in it is a US object with Country 601. Shooting them costs
//! a DPRK player friendly-fire points, and the field looks American.
//!
//! [`convert_field`] fixes a field for one side:
//!
//! * every object whose Country is on the other side (500s ↔ 600s) moves to
//!   the field's own country (the Airfield's Country when it is already on
//!   that side, else 601 for NATO and 503 for the DPRK, the country the
//!   bundled DPRK fields use);
//! * every object built from the other side's model is swapped for its
//!   counterpart from [`US_TO_SOVIET`] / [`SOVIET_TO_US`] (GMC CCKW ↔ GAZ-63,
//!   Willys ↔ GAZ-67B, US bomb racks ↔ FAB-100 stacks, F-86A ↔ MiG-15bis,
//!   AN/TPS-1C ↔ P-20, Bofors ↔ 61-K, …). Neutral objects (Country 0) keep
//!   their country but still get the matching model;
//! * flown aircraft (`Plane`) are left alone — field spawns and scrambles
//!   write their own.
//!
//! The table was built by hand from the game's `Models.Group` and the bundled
//! airfields; both sides of each pair are the same entity kind (Block ↔ Block,
//! Vehicle ↔ Vehicle).
//!
//! ## Public items
//! * `fn convert_field` / `struct Conversion`
//! * `fn wrong_side_objects` — how many objects belong to the other side
//!
//! ## Used by
//! * ui (Map base-map export, Airfield export, Airbases / Scramble pages)

use crate::aircraft::country_is_nato;
use crate::ast::Il2Entity;

/// (from script name, to Script, to Model).
type Swap = (&'static str, &'static str, &'static str);

/// NATO country written onto converted objects when the field has none.
pub const NATO_COUNTRY: i32 = 601;
/// DPRK country written onto converted objects when the field has none.
pub const DPRK_COUNTRY: i32 = 503;

/// What [`convert_field`] changed.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Conversion {
    /// Objects that moved to the field's country.
    pub recountried: usize,
    /// Objects swapped for the other side's model.
    pub remodeled: usize,
    /// The Airfield itself was on the other side.
    pub airfield_moved: bool,
    /// The country objects were moved to.
    pub country: i32,
}

impl Conversion {
    pub fn changed(&self) -> bool {
        self.recountried > 0 || self.remodeled > 0 || self.airfield_moved
    }

    /// One line for the export notes, or `None` when nothing changed.
    pub fn note(&self, field: &str, nato: bool) -> Option<String> {
        if !self.changed() {
            return None;
        }
        let side = if nato { "NATO" } else { "DPRK" };
        let models = if nato { "US" } else { "Soviet" };
        Some(format!(
            "{field}: converted for {side} — {} object(s) moved to country {}, {} swapped for {models} models{}",
            self.recountried,
            self.country,
            self.remodeled,
            if self.airfield_moved {
                " (the airfield itself was on the other side)"
            } else {
                ""
            }
        ))
    }
}

/// Lower-case script file name without folder or `.txt`:
/// `"LuaScripts\WorldObjects\BlocksDetail\static_car_gaz63.txt"` → `static_car_gaz63`.
fn script_name(script: &str) -> String {
    let path = script.trim().trim_matches('"');
    let file = path.rsplit(['\\', '/']).next().unwrap_or(path);
    let lower = file.to_ascii_lowercase();
    lower.strip_suffix(".txt").unwrap_or(&lower).to_string()
}

fn swap_table(nato: bool) -> &'static [Swap] {
    if nato { SOVIET_TO_US } else { US_TO_SOVIET }
}

fn counterpart(script: &str, nato: bool) -> Option<&'static Swap> {
    let name = script_name(script);
    swap_table(nato).iter().find(|(from, _, _)| *from == name)
}

/// Entities that carry a side: everything with a Country except flown aircraft.
fn carries_side(entity: &Il2Entity) -> bool {
    entity.block_type != "Plane" && entity.property("Country").is_some()
}

/// The country objects move to: the Airfield's own when it is on `nato`'s side.
fn field_country(root: &Il2Entity, nato: bool) -> i32 {
    let mut found = None;
    root.for_each(&mut |e| {
        if found.is_none() && e.block_type == "Airfield" {
            found = e
                .property("Country")
                .and_then(|v| v.trim().parse::<i32>().ok());
        }
    });
    match found {
        Some(c) if country_is_nato(c) == Some(nato) => c,
        _ if nato => NATO_COUNTRY,
        _ => DPRK_COUNTRY,
    }
}

/// Objects in `root` that belong to the other side of `nato`: their Country
/// is on the other side, or their model is the other side's.
pub fn wrong_side_objects(root: &Il2Entity, nato: bool) -> usize {
    let mut n = 0;
    root.for_each(&mut |e| {
        if !carries_side(e) {
            return;
        }
        let country = e
            .property("Country")
            .and_then(|v| v.trim().parse::<i32>().ok());
        let wrong_country = country.and_then(country_is_nato) == Some(!nato);
        let wrong_model = e
            .property("Script")
            .is_some_and(|s| counterpart(s, nato).is_some());
        if wrong_country || wrong_model {
            n += 1;
        }
    });
    n
}

/// Convert every object in `root` to the side `nato` (true = NATO).
pub fn convert_field(root: &mut Il2Entity, nato: bool) -> Conversion {
    let country = field_country(root, nato);
    let mut out = Conversion {
        country,
        ..Default::default()
    };
    root.for_each_mut(&mut |e| {
        if !carries_side(e) {
            return;
        }
        let current = e
            .property("Country")
            .and_then(|v| v.trim().parse::<i32>().ok());
        if current.and_then(country_is_nato) == Some(!nato) {
            e.set_property("Country", country.to_string());
            if e.block_type == "Airfield" {
                out.airfield_moved = true;
            } else {
                out.recountried += 1;
            }
        }
        if let Some((_, script, model)) = e.property("Script").and_then(|s| counterpart(s, nato)) {
            e.set_property("Script", format!("\"{script}\""));
            if e.property("Model").is_some() {
                e.set_property("Model", format!("\"{model}\""));
            }
            out.remodeled += 1;
        }
    });
    out
}

/// Counts of the other side's models left, by script name.
#[cfg(test)]
fn other_side_models(root: &Il2Entity, nato: bool) -> std::collections::BTreeMap<String, usize> {
    let mut found = std::collections::BTreeMap::new();
    root.for_each(&mut |e| {
        if !carries_side(e) {
            return;
        }
        if let Some(script) = e.property("Script")
            && counterpart(script, nato).is_some()
        {
            *found.entry(script_name(script)).or_insert(0) += 1;
        }
    });
    found
}

/// US model → Soviet counterpart.
const US_TO_SOVIET: &[Swap] = &[
    (
        "static_car_gmccckw",
        r"LuaScripts\WorldObjects\BlocksDetail\static_car_gaz63.txt",
        r"graphics\blocksdetail_statics\static_car_gaz63.mgm",
    ),
    (
        "static_car_gmccckwrefueler",
        r"LuaScripts\WorldObjects\BlocksDetail\static_car_studebakerrefueler.txt",
        r"graphics\blocksdetail_statics\static_car_studebakerrefueler.mgm",
    ),
    (
        "static_car_willysmb",
        r"LuaScripts\WorldObjects\BlocksDetail\static_car_gaz67b.txt",
        r"graphics\blocksdetail_statics\static_car_gaz67b.mgm",
    ),
    (
        "static_munition_us_bombrack_full",
        r"LuaScripts\WorldObjects\BlocksDetail\static_munition_su_fab100stack_full.txt",
        r"graphics\blocksdetail_statics\static_munition_su_fab100stack_full.mgm",
    ),
    (
        "static_munition_us_bombrack_half",
        r"LuaScripts\WorldObjects\BlocksDetail\static_munition_su_fab100stack_half.txt",
        r"graphics\blocksdetail_statics\static_munition_su_fab100stack_half.mgm",
    ),
    (
        "static_munition_us_bombrack_empty",
        r"LuaScripts\WorldObjects\BlocksDetail\static_munition_su_fab100stack_empty.txt",
        r"graphics\blocksdetail_statics\static_munition_su_fab100stack_empty.mgm",
    ),
    (
        "static_munition_us_fueltankstack",
        r"LuaScripts\WorldObjects\BlocksDetail\static_munition_su_fueltank250stack.txt",
        r"graphics\blocksdetail_statics\static_munition_su_fueltank250stack.mgm",
    ),
    (
        "static_equipment_cargocart_m5_bomb",
        r"LuaScripts\WorldObjects\BlocksDetail\static_munition_su_fab100stack_full_a.txt",
        r"graphics\blocksdetail_statics\static_munition_su_fab100stack_full_a.mgm",
    ),
    (
        "static_equipment_cargocart_m5_ammo",
        r"LuaScripts\WorldObjects\Blocks\mil_ammoboxes_02.txt",
        r"graphics\blocks\mil_ammoboxes_02.mgm",
    ),
    (
        "static_equipment_cargocart_m5_empty",
        r"LuaScripts\WorldObjects\BlocksDetail\static_munition_su_fab100stack_empty_a.txt",
        r"graphics\blocksdetail_statics\static_munition_su_fab100stack_empty_a.mgm",
    ),
    (
        "arf_equip_apu_us1950",
        r"LuaScripts\WorldObjects\BlocksDetail\arf_equip_apu_su1950.txt",
        r"graphics\blocksdetail_statics\arf_equip_apu_su1950.mgm",
    ),
    (
        "arf_equip_engine_j33",
        r"LuaScripts\WorldObjects\BlocksDetail\arf_equip_engine_vk1.txt",
        r"graphics\blocksdetail_statics\arf_equip_engine_vk1.mgm",
    ),
    (
        "arf_equip_engine_j47",
        r"LuaScripts\WorldObjects\BlocksDetail\arf_equip_engine_vk1.txt",
        r"graphics\blocksdetail_statics\arf_equip_engine_vk1.mgm",
    ),
    (
        "static_plane_f86a5",
        r"LuaScripts\WorldObjects\BlocksDetail\static_plane_mig15bis.txt",
        r"graphics\blocksdetail_statics\static_plane_mig15bis.mgm",
    ),
    (
        "static_plane_f86a5_notail",
        r"LuaScripts\WorldObjects\BlocksDetail\static_plane_mig15bis_notail.txt",
        r"graphics\blocksdetail_statics\static_plane_mig15bis_notail.mgm",
    ),
    (
        "static_plane_f86a5_tail",
        r"LuaScripts\WorldObjects\BlocksDetail\static_plane_mig15bis_tail.txt",
        r"graphics\blocksdetail_statics\static_plane_mig15bis_tail.mgm",
    ),
    (
        "static_plane_f86a5_jacked",
        r"LuaScripts\WorldObjects\BlocksDetail\static_plane_mig15bis_jacked.txt",
        r"graphics\blocksdetail_statics\static_plane_mig15bis_jacked.mgm",
    ),
    (
        "static_plane_f84e",
        r"LuaScripts\WorldObjects\BlocksDetail\static_plane_mig15bis.txt",
        r"graphics\blocksdetail_statics\static_plane_mig15bis.mgm",
    ),
    (
        "static_plane_f80c10",
        r"LuaScripts\WorldObjects\BlocksDetail\static_plane_mig15bis.txt",
        r"graphics\blocksdetail_statics\static_plane_mig15bis.mgm",
    ),
    (
        "static_plane_f51d",
        r"LuaScripts\WorldObjects\BlocksDetail\static_plane_yak9p.txt",
        r"graphics\blocksdetail_statics\static_plane_yak9p.mgm",
    ),
    (
        "static_plane_c47b",
        r"LuaScripts\WorldObjects\BlocksDetail\static_plane_li2t.txt",
        r"graphics\blocksdetail_statics\static_plane_li2t.mgm",
    ),
    (
        "gmc-cckw",
        r"LuaScripts\WorldObjects\vehicles\gaz63.txt",
        r"graphics\vehicles\gaz63\gaz63.mgm",
    ),
    (
        "gmc-cckw-refueler",
        r"LuaScripts\WorldObjects\vehicles\studebakerus6-refueler.txt",
        r"graphics\vehicles\studebakerus6-refueler\studebakerus6-refueler.mgm",
    ),
    (
        "willysmb",
        r"LuaScripts\WorldObjects\vehicles\gaz67b.txt",
        r"graphics\vehicles\gaz67b\gaz67b.mgm",
    ),
    (
        "dodgewc52",
        r"LuaScripts\WorldObjects\vehicles\gaz67b.txt",
        r"graphics\vehicles\gaz67b\gaz67b.mgm",
    ),
    (
        "dodgewc54",
        r"LuaScripts\WorldObjects\vehicles\gaz55.txt",
        r"graphics\vehicles\gaz55\gaz55.mgm",
    ),
    (
        "m4a3e8",
        r"LuaScripts\WorldObjects\vehicles\t34-85.txt",
        r"graphics\vehicles\t34-85\t34-85.mgm",
    ),
    (
        "m46",
        r"LuaScripts\WorldObjects\vehicles\t34-85.txt",
        r"graphics\vehicles\t34-85\t34-85.mgm",
    ),
    (
        "m40",
        r"LuaScripts\WorldObjects\vehicles\isu122.txt",
        r"graphics\vehicles\isu122\isu122.mgm",
    ),
    (
        "m7b1",
        r"LuaScripts\WorldObjects\vehicles\su76m.txt",
        r"graphics\vehicles\su76m\su76m.mgm",
    ),
    (
        "m16-mgmc",
        r"LuaScripts\WorldObjects\fixedobjects\zpuvz53.txt",
        r"graphics\fixedobjects\zpuvz53\zpuvz53.mgm",
    ),
    (
        "m19",
        r"LuaScripts\WorldObjects\fixedobjects\zpuvz53.txt",
        r"graphics\fixedobjects\zpuvz53\zpuvz53.mgm",
    ),
    (
        "squad-mg-1950-usa",
        r"LuaScripts\WorldObjects\vehicles\squad-mg-1950-dprk.txt",
        r"graphics\vehicles\infantry\squad-mg-1950-dprk.mgm",
    ),
    (
        "squad-rifle-1950-usa",
        r"LuaScripts\WorldObjects\vehicles\squad-rifle-1950-dprk.txt",
        r"graphics\vehicles\infantry\squad-rifle-1950-dprk.mgm",
    ),
    (
        "squad-smg-1950-usa",
        r"LuaScripts\WorldObjects\vehicles\squad-smg-1950-dprk.txt",
        r"graphics\vehicles\infantry\squad-smg-1950-dprk.mgm",
    ),
    (
        "ge1942a",
        r"LuaScripts\WorldObjects\fixedobjects\rp15-1.txt",
        r"graphics\fixedobjects\rp15-1\rp15-1.mgm",
    ),
    (
        "ge1942a-generator",
        r"LuaScripts\WorldObjects\fixedobjects\rp15-1.txt",
        r"graphics\fixedobjects\rp15-1\rp15-1.mgm",
    ),
    (
        "antps1c",
        r"LuaScripts\WorldObjects\fixedobjects\p20.txt",
        r"graphics\fixedobjects\p20\p20.mgm",
    ),
    (
        "ancps6b",
        r"LuaScripts\WorldObjects\fixedobjects\p20.txt",
        r"graphics\fixedobjects\p20\p20.mgm",
    ),
    (
        "ancps1",
        r"LuaScripts\WorldObjects\fixedobjects\p8.txt",
        r"graphics\fixedobjects\p8\p8.mgm",
    ),
    (
        "ancps4",
        r"LuaScripts\WorldObjects\fixedobjects\p8-interrogator.txt",
        r"graphics\fixedobjects\p8\p8-interrogator.mgm",
    ),
    (
        "ancps6b-control",
        r"LuaScripts\WorldObjects\fixedobjects\p8-interrogator.txt",
        r"graphics\fixedobjects\p8\p8-interrogator.mgm",
    ),
    (
        "ancps6b-generator",
        r"LuaScripts\WorldObjects\fixedobjects\rp15-1.txt",
        r"graphics\fixedobjects\rp15-1\rp15-1.mgm",
    ),
    (
        "boforsl60",
        r"LuaScripts\WorldObjects\fixedobjects\61k.txt",
        r"graphics\fixedobjects\61k\61k.mgm",
    ),
    (
        "m2aaa90",
        r"LuaScripts\WorldObjects\fixedobjects\ks12.txt",
        r"graphics\fixedobjects\ks12\ks12.mgm",
    ),
    (
        "m1aaa120",
        r"LuaScripts\WorldObjects\fixedobjects\ks19.txt",
        r"graphics\fixedobjects\ks19\ks19.mgm",
    ),
    (
        "m2cal50-aa",
        r"LuaScripts\WorldObjects\fixedobjects\dshk-aa.txt",
        r"graphics\fixedobjects\dshk\dshk-aa.mgm",
    ),
    (
        "m1919-aa",
        r"LuaScripts\WorldObjects\fixedobjects\sg-aa.txt",
        r"graphics\fixedobjects\sg\sg-aa.mgm",
    ),
    (
        "m2cal50",
        r"LuaScripts\WorldObjects\fixedobjects\dshk.txt",
        r"graphics\fixedobjects\dshk\dshk.mgm",
    ),
    (
        "m1919",
        r"LuaScripts\WorldObjects\fixedobjects\sg.txt",
        r"graphics\fixedobjects\sg\sg.mgm",
    ),
    (
        "m2a1-105mm",
        r"LuaScripts\WorldObjects\fixedobjects\m30.txt",
        r"graphics\fixedobjects\m30\m30.mgm",
    ),
    (
        "m1a1-155mm",
        r"LuaScripts\WorldObjects\fixedobjects\ml20.txt",
        r"graphics\fixedobjects\ml20\ml20.mgm",
    ),
    (
        "m2-longtom",
        r"LuaScripts\WorldObjects\fixedobjects\ml20.txt",
        r"graphics\fixedobjects\ml20\ml20.mgm",
    ),
    (
        "m29-mortar",
        r"LuaScripts\WorldObjects\fixedobjects\bm37.txt",
        r"graphics\fixedobjects\bm37\bm37.mgm",
    ),
    (
        "m30-mortar",
        r"LuaScripts\WorldObjects\fixedobjects\pm43.txt",
        r"graphics\fixedobjects\pm43\pm43.mgm",
    ),
];

/// Soviet model → US counterpart.
const SOVIET_TO_US: &[Swap] = &[
    (
        "static_car_gaz63",
        r"LuaScripts\WorldObjects\BlocksDetail\static_car_gmccckw.txt",
        r"graphics\blocksdetail_statics\static_car_gmccckw.mgm",
    ),
    (
        "static_car_studebakerrefueler",
        r"LuaScripts\WorldObjects\BlocksDetail\static_car_gmccckwrefueler.txt",
        r"graphics\blocksdetail_statics\static_car_gmccckwrefueler.mgm",
    ),
    (
        "static_car_gaz67b",
        r"LuaScripts\WorldObjects\BlocksDetail\static_car_willysmb.txt",
        r"graphics\blocksdetail_statics\static_car_willysmb.mgm",
    ),
    (
        "static_munition_su_fab100stack_full",
        r"LuaScripts\WorldObjects\BlocksDetail\static_munition_us_bombrack_full.txt",
        r"graphics\blocksdetail_statics\static_munition_us_bombrack_full.mgm",
    ),
    (
        "static_munition_su_fab100stack_full_a",
        r"LuaScripts\WorldObjects\BlocksDetail\static_munition_us_bombrack_full.txt",
        r"graphics\blocksdetail_statics\static_munition_us_bombrack_full.mgm",
    ),
    (
        "static_munition_su_fab100stack_half",
        r"LuaScripts\WorldObjects\BlocksDetail\static_munition_us_bombrack_half.txt",
        r"graphics\blocksdetail_statics\static_munition_us_bombrack_half.mgm",
    ),
    (
        "static_munition_su_fab100stack_half_a",
        r"LuaScripts\WorldObjects\BlocksDetail\static_munition_us_bombrack_half.txt",
        r"graphics\blocksdetail_statics\static_munition_us_bombrack_half.mgm",
    ),
    (
        "static_munition_su_fab100stack_empty",
        r"LuaScripts\WorldObjects\BlocksDetail\static_munition_us_bombrack_empty.txt",
        r"graphics\blocksdetail_statics\static_munition_us_bombrack_empty.mgm",
    ),
    (
        "static_munition_su_fab100stack_empty_a",
        r"LuaScripts\WorldObjects\BlocksDetail\static_munition_us_bombrack_empty.txt",
        r"graphics\blocksdetail_statics\static_munition_us_bombrack_empty.mgm",
    ),
    (
        "static_munition_su_fueltank250stack",
        r"LuaScripts\WorldObjects\BlocksDetail\static_munition_us_fueltankstack.txt",
        r"graphics\blocksdetail_statics\static_munition_us_fueltankstack.mgm",
    ),
    (
        "arf_equip_apu_su1950",
        r"LuaScripts\WorldObjects\BlocksDetail\arf_equip_apu_us1950.txt",
        r"graphics\blocksdetail_statics\arf_equip_apu_us1950.mgm",
    ),
    (
        "arf_equip_engine_vk1",
        r"LuaScripts\WorldObjects\BlocksDetail\arf_equip_engine_j47.txt",
        r"graphics\blocksdetail_statics\arf_equip_engine_j47.mgm",
    ),
    (
        "static_plane_mig15bis",
        r"LuaScripts\WorldObjects\BlocksDetail\static_plane_f86a5.txt",
        r"graphics\blocksdetail_statics\static_plane_f86a5.mgm",
    ),
    (
        "static_plane_mig15bis_notail",
        r"LuaScripts\WorldObjects\BlocksDetail\static_plane_f86a5_notail.txt",
        r"graphics\blocksdetail_statics\static_plane_f86a5_notail.mgm",
    ),
    (
        "static_plane_mig15bis_tail",
        r"LuaScripts\WorldObjects\BlocksDetail\static_plane_f86a5_tail.txt",
        r"graphics\blocksdetail_statics\static_plane_f86a5_tail.mgm",
    ),
    (
        "static_plane_mig15bis_jacked",
        r"LuaScripts\WorldObjects\BlocksDetail\static_plane_f86a5_jacked.txt",
        r"graphics\blocksdetail_statics\static_plane_f86a5_jacked.mgm",
    ),
    (
        "static_plane_yak9p",
        r"LuaScripts\WorldObjects\BlocksDetail\static_plane_f51d.txt",
        r"graphics\blocksdetail_statics\static_plane_f51d.mgm",
    ),
    (
        "static_plane_la11",
        r"LuaScripts\WorldObjects\BlocksDetail\static_plane_f51d.txt",
        r"graphics\blocksdetail_statics\static_plane_f51d.mgm",
    ),
    (
        "static_plane_il10",
        r"LuaScripts\WorldObjects\BlocksDetail\static_plane_f51d.txt",
        r"graphics\blocksdetail_statics\static_plane_f51d.mgm",
    ),
    (
        "static_plane_tu2",
        r"LuaScripts\WorldObjects\BlocksDetail\static_plane_c47b.txt",
        r"graphics\blocksdetail_statics\static_plane_c47b.mgm",
    ),
    (
        "static_plane_li2t",
        r"LuaScripts\WorldObjects\BlocksDetail\static_plane_c47b.txt",
        r"graphics\blocksdetail_statics\static_plane_c47b.mgm",
    ),
    (
        "gaz63",
        r"LuaScripts\WorldObjects\vehicles\gmc-cckw.txt",
        r"graphics\vehicles\gmc-cckw\gmc-cckw.mgm",
    ),
    (
        "gaz67b",
        r"LuaScripts\WorldObjects\vehicles\willysmb.txt",
        r"graphics\vehicles\willysmb\willysmb.mgm",
    ),
    (
        "gaz55",
        r"LuaScripts\WorldObjects\vehicles\dodgewc54.txt",
        r"graphics\vehicles\dodgewc54\dodgewc54.mgm",
    ),
    (
        "studebakerus6",
        r"LuaScripts\WorldObjects\vehicles\gmc-cckw.txt",
        r"graphics\vehicles\gmc-cckw\gmc-cckw.mgm",
    ),
    (
        "studebakerus6-refueler",
        r"LuaScripts\WorldObjects\vehicles\gmc-cckw-refueler.txt",
        r"graphics\vehicles\gmc-cckw-refueler\gmc-cckw-refueler.mgm",
    ),
    (
        "studebakerus6-tanker",
        r"LuaScripts\WorldObjects\vehicles\gmc-cckw-refueler.txt",
        r"graphics\vehicles\gmc-cckw-refueler\gmc-cckw-refueler.mgm",
    ),
    (
        "t34-85",
        r"LuaScripts\WorldObjects\vehicles\m4a3e8.txt",
        r"graphics\vehicles\m4a3e8\m4a3e8.mgm",
    ),
    (
        "is2",
        r"LuaScripts\WorldObjects\vehicles\m46.txt",
        r"graphics\vehicles\m46\m46.mgm",
    ),
    (
        "isu122",
        r"LuaScripts\WorldObjects\vehicles\m40.txt",
        r"graphics\vehicles\m40\m40.mgm",
    ),
    (
        "su76m",
        r"LuaScripts\WorldObjects\vehicles\m7b1.txt",
        r"graphics\vehicles\m7b1\m7b1.mgm",
    ),
    (
        "squad-mg-1950-dprk",
        r"LuaScripts\WorldObjects\vehicles\squad-mg-1950-usa.txt",
        r"graphics\vehicles\infantry\squad-mg-1950-usa.mgm",
    ),
    (
        "squad-rifle-1950-dprk",
        r"LuaScripts\WorldObjects\vehicles\squad-rifle-1950-usa.txt",
        r"graphics\vehicles\infantry\squad-rifle-1950-usa.mgm",
    ),
    (
        "squad-smg-1950-dprk",
        r"LuaScripts\WorldObjects\vehicles\squad-smg-1950-usa.txt",
        r"graphics\vehicles\infantry\squad-smg-1950-usa.mgm",
    ),
    (
        "squad-mg-1950-prc",
        r"LuaScripts\WorldObjects\vehicles\squad-mg-1950-usa.txt",
        r"graphics\vehicles\infantry\squad-mg-1950-usa.mgm",
    ),
    (
        "squad-rifle-1950-prc",
        r"LuaScripts\WorldObjects\vehicles\squad-rifle-1950-usa.txt",
        r"graphics\vehicles\infantry\squad-rifle-1950-usa.mgm",
    ),
    (
        "squad-smg-1950-prc",
        r"LuaScripts\WorldObjects\vehicles\squad-smg-1950-usa.txt",
        r"graphics\vehicles\infantry\squad-smg-1950-usa.mgm",
    ),
    (
        "rp15-1",
        r"LuaScripts\WorldObjects\fixedobjects\ge1942a-generator.txt",
        r"graphics\fixedobjects\ge1942a\ge1942a-generator.mgm",
    ),
    (
        "p20",
        r"LuaScripts\WorldObjects\fixedobjects\antps1c.txt",
        r"graphics\fixedobjects\antps1c\antps1c.mgm",
    ),
    (
        "p8",
        r"LuaScripts\WorldObjects\fixedobjects\ancps1.txt",
        r"graphics\fixedobjects\ancps1\ancps1.mgm",
    ),
    (
        "p8-interrogator",
        r"LuaScripts\WorldObjects\fixedobjects\ancps4.txt",
        r"graphics\fixedobjects\ancps4\ancps4.mgm",
    ),
    (
        "61k",
        r"LuaScripts\WorldObjects\fixedobjects\boforsl60.txt",
        r"graphics\fixedobjects\boforsl60\boforsl60.mgm",
    ),
    (
        "72k",
        r"LuaScripts\WorldObjects\fixedobjects\boforsl60.txt",
        r"graphics\fixedobjects\boforsl60\boforsl60.mgm",
    ),
    (
        "s60",
        r"LuaScripts\WorldObjects\fixedobjects\boforsl60.txt",
        r"graphics\fixedobjects\boforsl60\boforsl60.mgm",
    ),
    (
        "ks12",
        r"LuaScripts\WorldObjects\fixedobjects\m2aaa90.txt",
        r"graphics\fixedobjects\m2aaa90\m2aaa90.mgm",
    ),
    (
        "ks19",
        r"LuaScripts\WorldObjects\fixedobjects\m1aaa120.txt",
        r"graphics\fixedobjects\m1aaa120\m1aaa120.mgm",
    ),
    (
        "dshk-aa",
        r"LuaScripts\WorldObjects\fixedobjects\m2cal50-aa.txt",
        r"graphics\fixedobjects\m2cal50\m2cal50-aa.mgm",
    ),
    (
        "sg-aa",
        r"LuaScripts\WorldObjects\fixedobjects\m1919-aa.txt",
        r"graphics\fixedobjects\m1919\m1919-aa.mgm",
    ),
    (
        "zpuvz53",
        r"LuaScripts\WorldObjects\fixedobjects\m2cal50-aa.txt",
        r"graphics\fixedobjects\m2cal50\m2cal50-aa.mgm",
    ),
    (
        "dshk",
        r"LuaScripts\WorldObjects\fixedobjects\m2cal50.txt",
        r"graphics\fixedobjects\m2cal50\m2cal50.mgm",
    ),
    (
        "sg",
        r"LuaScripts\WorldObjects\fixedobjects\m1919.txt",
        r"graphics\fixedobjects\m1919\m1919.mgm",
    ),
    (
        "zis3",
        r"LuaScripts\WorldObjects\fixedobjects\m2a1-105mm.txt",
        r"graphics\fixedobjects\m2a1-105mm\m2a1-105mm.mgm",
    ),
    (
        "m30",
        r"LuaScripts\WorldObjects\fixedobjects\m2a1-105mm.txt",
        r"graphics\fixedobjects\m2a1-105mm\m2a1-105mm.mgm",
    ),
    (
        "ml20",
        r"LuaScripts\WorldObjects\fixedobjects\m1a1-155mm.txt",
        r"graphics\fixedobjects\m1a1-155mm\m1a1-155mm.mgm",
    ),
    (
        "bm37",
        r"LuaScripts\WorldObjects\fixedobjects\m29-mortar.txt",
        r"graphics\fixedobjects\m29-mortar\m29-mortar.mgm",
    ),
    (
        "pm43",
        r"LuaScripts\WorldObjects\fixedobjects\m30-mortar.txt",
        r"graphics\fixedobjects\m30-mortar\m30-mortar.mgm",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse_il2_document;
    use std::collections::BTreeMap;

    fn bundled(name: &str) -> Il2Entity {
        let path = format!("{}/assets/airfields/{name}", env!("CARGO_MANIFEST_DIR"));
        let text = std::fs::read_to_string(&path).expect("bundled airfield");
        parse_il2_document(&text).expect("parse")
    }

    fn countries(root: &Il2Entity) -> BTreeMap<i32, usize> {
        let mut out = BTreeMap::new();
        root.for_each(&mut |e| {
            if carries_side(e)
                && let Some(c) = e
                    .property("Country")
                    .and_then(|v| v.trim().parse::<i32>().ok())
            {
                *out.entry(c).or_insert(0) += 1;
            }
        });
        out
    }

    #[test]
    fn yangsu_ri_listed_for_the_dprk_loses_every_us_object() {
        for file in ["K-49_Yangsu-ri_AF_503.Group", "K-49_Yangsu-ri_AF_601.Group"] {
            let mut root = bundled(file);
            let report = convert_field(&mut root, false);
            assert_eq!(wrong_side_objects(&root, false), 0, "{file}");
            assert!(other_side_models(&root, false).is_empty(), "{file}");
            assert!(
                countries(&root)
                    .keys()
                    .all(|c| country_is_nato(*c) != Some(true)),
                "{file}: {:?}",
                countries(&root)
            );
            assert!(report.changed(), "{file}");
            assert_eq!(report.country, DPRK_COUNTRY);
        }
    }

    #[test]
    fn a_dprk_field_used_by_nato_turns_american() {
        let mut root = bundled("K-20_Sinmak_AF_503.Group");
        assert!(wrong_side_objects(&root, true) > 0);
        let report = convert_field(&mut root, true);
        assert_eq!(wrong_side_objects(&root, true), 0);
        assert!(report.airfield_moved);
        assert_eq!(report.country, NATO_COUNTRY);
        assert!(
            countries(&root)
                .keys()
                .all(|c| country_is_nato(*c) != Some(false))
        );
        let mut scripts = Vec::new();
        root.for_each(&mut |e| {
            if let Some(s) = e.property("Script") {
                scripts.push(script_name(s));
            }
        });
        assert!(
            !scripts
                .iter()
                .any(|s| s == "static_munition_su_fueltank250stack")
        );
        assert!(
            scripts
                .iter()
                .any(|s| s == "static_munition_us_fueltankstack")
        );
    }

    #[test]
    fn converting_twice_changes_nothing_more() {
        let mut root = bundled("K-14_Kimpo_AF_503.Group");
        convert_field(&mut root, true);
        let again = convert_field(&mut root, true);
        assert!(!again.changed(), "{again:?}");
    }

    #[test]
    fn neutral_objects_keep_country_zero_and_flown_planes_are_left_alone() {
        let text = r#"Group
{
  Name = "F";
  Index = 1;
  Desc = "";
  Block
  {
    Name = "Truck";
    Index = 2;
    LinkTrId = 0;
    XPos = 0.000;
    YPos = 0.000;
    ZPos = 0.000;
    XOri = 0.00;
    YOri = 0.00;
    ZOri = 0.00;
    Model = "graphics\blocksdetail_statics\static_car_gmccckw.mgm";
    Script = "LuaScripts\WorldObjects\BlocksDetail\static_car_gmccckw.txt";
    Country = 0;
    Desc = "";
    Durability = 5000;
    DamageReport = 50;
    DamageThreshold = 1;
    DeleteAfterDeath = 1;
  }
  Plane
  {
    Name = "Sabre";
    Index = 3;
    LinkTrId = 0;
    XPos = 0.000;
    YPos = 0.000;
    ZPos = 0.000;
    XOri = 0.00;
    YOri = 0.00;
    ZOri = 0.00;
    Script = "LuaScripts\WorldObjects\Planes\f86a5.txt";
    Model = "graphics\planes\f86a5\f86a5.mgm";
    Country = 601;
    Desc = "";
  }
}
"#;
        let mut root = parse_il2_document(text).expect("parse");
        let report = convert_field(&mut root, false);
        assert_eq!(report.recountried, 0);
        assert_eq!(report.remodeled, 1);
        let truck = &root.children[0];
        assert_eq!(truck.property("Country"), Some("0"));
        assert_eq!(
            truck.property("Script"),
            Some(r#""LuaScripts\WorldObjects\BlocksDetail\static_car_gaz63.txt""#)
        );
        assert_eq!(
            truck.property("Model"),
            Some(r#""graphics\blocksdetail_statics\static_car_gaz63.mgm""#)
        );
        let plane = &root.children[1];
        assert_eq!(plane.property("Country"), Some("601"));
        assert_eq!(script_name(plane.property("Script").unwrap()), "f86a5");
    }

    #[test]
    fn every_swap_target_exists_in_the_game_catalog() {
        let path = format!("{}/assets/Models.Group", env!("CARGO_MANIFEST_DIR"));
        let catalog = std::fs::read_to_string(path)
            .expect("catalog")
            .to_ascii_lowercase();
        let mut fields = String::new();
        for entry in
            std::fs::read_dir(format!("{}/assets/airfields", env!("CARGO_MANIFEST_DIR"))).unwrap()
        {
            let p = entry.unwrap().path();
            if p.extension().is_some_and(|e| e == "Group") {
                fields.push_str(&std::fs::read_to_string(p).unwrap().to_ascii_lowercase());
            }
        }
        for (from, script, model) in US_TO_SOVIET.iter().chain(SOVIET_TO_US) {
            let s = script.to_ascii_lowercase();
            let m = model.to_ascii_lowercase();
            assert!(
                catalog.contains(&s) || fields.contains(&s),
                "{from}: {script}"
            );
            assert!(
                catalog.contains(&m) || fields.contains(&m),
                "{from}: {model}"
            );
            // No pair maps a model onto itself, and no target is itself swapped back
            // by the same table (so a second pass changes nothing).
            let to = script_name(script);
            assert_ne!(&to, from);
        }
        for table in [US_TO_SOVIET, SOVIET_TO_US] {
            for (_, script, _) in table {
                let to = script_name(script);
                assert!(!table.iter().any(|(from, _, _)| *from == to), "{to} chains");
            }
        }
    }
}
