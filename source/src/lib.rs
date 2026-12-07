#![no_std]

extern crate alloc;

mod tables;
mod native;

use alloc::string::String;
use forge::log::prelude::*;
use forge::sys::imgui::ImVec2;

use tables::*;

// ============ 配置（16 套组合）============
macro_rules! slot_fields {
    ($( $i:expr => ($en:ident, $m:ident, $c:ident, $a:ident, $b:ident, $c2:ident, $name:ident) ),* $(,)?) => {
        #[derive(Clone, forge::IniDeserialize, forge::IniSerialize, Default)]
        struct Config {
            $( $en: bool, $m: u8, $c: u8, $a: u8, $b: u8, $c2: u8, $name: String, )*
        }

        static mut CONFIG: Config = Config {
            $( $en: false, $m: 0, $c: 0, $a: UNSELECTED, $b: UNSELECTED, $c2: UNSELECTED, $name: String::new(), )*
        };

        fn preset_name(config: &mut Config, index: usize) -> &mut String {
            match index {
                $( $i => &mut config.$name, )*
                _ => unreachable!(),
            }
        }

        fn get_slot(cfg: &mut Config, i: usize) -> (&mut bool, &mut u8, &mut u8, &mut u8, &mut u8, &mut u8) {
            match i {
                $( $i => (&mut cfg.$en, &mut cfg.$m, &mut cfg.$c, &mut cfg.$a, &mut cfg.$b, &mut cfg.$c2), )*
                _ => (&mut cfg.slot15_enabled, &mut cfg.slot15_meal, &mut cfg.slot15_combo,
                      &mut cfg.slot15_ska, &mut cfg.slot15_skb, &mut cfg.slot15_skc),
            }
        }
    };
}

slot_fields!(
    0 => (slot0_enabled, slot0_meal, slot0_combo, slot0_ska, slot0_skb, slot0_skc, slot0_name),
    1 => (slot1_enabled, slot1_meal, slot1_combo, slot1_ska, slot1_skb, slot1_skc, slot1_name),
    2 => (slot2_enabled, slot2_meal, slot2_combo, slot2_ska, slot2_skb, slot2_skc, slot2_name),
    3 => (slot3_enabled, slot3_meal, slot3_combo, slot3_ska, slot3_skb, slot3_skc, slot3_name),
    4 => (slot4_enabled, slot4_meal, slot4_combo, slot4_ska, slot4_skb, slot4_skc, slot4_name),
    5 => (slot5_enabled, slot5_meal, slot5_combo, slot5_ska, slot5_skb, slot5_skc, slot5_name),
    6 => (slot6_enabled, slot6_meal, slot6_combo, slot6_ska, slot6_skb, slot6_skc, slot6_name),
    7 => (slot7_enabled, slot7_meal, slot7_combo, slot7_ska, slot7_skb, slot7_skc, slot7_name),
    8 => (slot8_enabled, slot8_meal, slot8_combo, slot8_ska, slot8_skb, slot8_skc, slot8_name),
    9 => (slot9_enabled, slot9_meal, slot9_combo, slot9_ska, slot9_skb, slot9_skc, slot9_name),
    10 => (slot10_enabled, slot10_meal, slot10_combo, slot10_ska, slot10_skb, slot10_skc, slot10_name),
    11 => (slot11_enabled, slot11_meal, slot11_combo, slot11_ska, slot11_skb, slot11_skc, slot11_name),
    12 => (slot12_enabled, slot12_meal, slot12_combo, slot12_ska, slot12_skb, slot12_skc, slot12_name),
    13 => (slot13_enabled, slot13_meal, slot13_combo, slot13_ska, slot13_skb, slot13_skc, slot13_name),
    14 => (slot14_enabled, slot14_meal, slot14_combo, slot14_ska, slot14_skb, slot14_skc, slot14_name),
    15 => (slot15_enabled, slot15_meal, slot15_combo, slot15_ska, slot15_skb, slot15_skc, slot15_name),
);

const UNSELECTED: u8 = u8::MAX;

/// 某猫饭（kcm 索引）的技能组
fn meal_group(kcm_idx: usize) -> u32 {
    if kcm_idx >= KCM_COUNT {
        return 0;
    }
    KCM_RECORDS[kcm_idx][0x1B] as u32
}

/// 该组内组合列表 -> 返回 COMBOS 索引数组
fn combos_for_group(group: u32, out: &mut [u8; 32]) -> usize {
    let mut n = 0;
    for i in 0..COMBO_COUNT {
        if COMBOS[i].group == group {
            if n < 32 {
                out[n] = i as u8;
            }
            n += 1;
        }
    }
    n
}

// ============ INI ============
static NATIVE_MENU_READY: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

fn load_config() {
    unsafe {
        use forge::config::IniDeserialize;
        if forge::fs::savedata::mount() {
            let mp = forge::fs::savedata::mount_point();
            let path = alloc::format!("{}:/saved_meal_presets.ini", mp);
            if forge::fs::file_exists(&path) {
                if let Ok(ini) = forge::config::ini::Reader::read(&path) {
                    CONFIG = Config::from_ini(&ini);
                }
            }
            forge::fs::savedata::unmount();
        }
    }
}

fn save_config(config: &mut Config) -> Result<(), alloc::string::String> {
    for index in 0..16 {
        let (enabled, meal, combo, first, second, third) = get_slot(config, index);
        if !*enabled {
            continue;
        }
        let combination = COMBOS.get(*combo as usize)
            .filter(|entry| (*meal as usize) < KCM_COUNT && entry.group == meal_group(*meal as usize))
            .ok_or_else(|| alloc::format!("组合 {:02} 请选择猫饭和酱汁口味", index + 1))?;
        for (slot, choice) in combination.slots.iter().zip([*first, *second, *third]) {
            let pool_len = match slot {
                0x42 => POOL_DAILY.len(),
                0x43 => POOL_WINE.len(),
                _ => continue,
            };
            if choice as usize >= pool_len {
                return Err(alloc::format!("组合 {:02} 还有随机技能未选定", index + 1));
            }
        }
    }
    unsafe {
        use forge::config::IniSerialize;
        if !forge::fs::savedata::mount() {
            return Err("无法挂载 savedata".into());
        }
        let mp = forge::fs::savedata::mount_point();
        let path = alloc::format!("{}:/saved_meal_presets.ini", mp);
        let ini = config.to_ini();
        let r = forge::config::ini::Writer::write(&path, &ini);
        forge::fs::savedata::unmount();
        if r.is_err() {
            return Err("写入失败".into());
        }
        Ok(())
    }
}

// ============ Forge 菜单 ============
static mut STATUS: alloc::string::String = alloc::string::String::new();

unsafe fn set_status(msg: &str) {
    STATUS = alloc::string::String::from(msg);
}

// 预构建的 CString 名称表（初始化一次）
static mut MEAL_CS: [*const core::ffi::c_char; 99] = [core::ptr::null(); 99];
static mut SKILL_CS: [*const core::ffi::c_char; 0x42] = [core::ptr::null(); 0x42];
static mut COMBO_CS: [*const core::ffi::c_char; 68] = [core::ptr::null(); 68];
static mut POOL_DAILY_CS: [*const core::ffi::c_char; 64] = [core::ptr::null(); 64];
static mut POOL_WINE_CS: [*const core::ffi::c_char; 32] = [core::ptr::null(); 32];

unsafe fn leak_cstr(s: alloc::string::String) -> *const core::ffi::c_char {
    match alloc::ffi::CString::new(s) {
        Ok(c) => {
            let leaked: &'static mut alloc::ffi::CString = alloc::boxed::Box::leak(alloc::boxed::Box::new(c));
            leaked.as_ptr() as *const core::ffi::c_char
        }
        Err(_) => core::ptr::null(),
    }
}

fn meal_label(index: usize) -> alloc::string::String {
    use core::fmt::Write;
    let record = &KCM_RECORDS[index];
    let effects = [
        ("攻击力", record[0x0D]),
        ("防御力", record[0x0E]),
        ("火耐性", record[0x0F]),
        ("水耐性", record[0x10]),
        ("雷耐性", record[0x11]),
        ("冰耐性", record[0x12]),
        ("龙耐性", record[0x13]),
        ("体力", record[0x09]),
        ("耐力", record[0x0A]),
    ];
    let mut label = alloc::string::String::from(MEAL_NAMES[index]);
    let mut separator = "（";
    for (name, value) in effects {
        if value > 0 {
            let _ = write!(label, "{separator}{name}+{value}");
            separator = "，";
        }
    }
    if separator == "，" {
        label.push('）');
    }
    label
}

unsafe fn build_name_tables() {
    if MEAL_CS[0].is_null() {
        for i in 0..MEAL_NAME_COUNT {
            MEAL_CS[i] = leak_cstr(meal_label(i));
        }
    }
    if SKILL_CS[0].is_null() {
        for i in 0..SKILL_NAMES.len() {
            SKILL_CS[i] = leak_cstr(alloc::string::String::from(SKILL_NAMES[i]));
        }
    }
    if COMBO_CS[0].is_null() {
        for i in 0..COMBO_COUNT {
            let c = &COMBOS[i];
            COMBO_CS[i] = leak_cstr(alloc::format!("{} {}", c.sauce_name, c.taste_name));
        }
    }
    if POOL_DAILY_CS[0].is_null() {
        for i in 0..POOL_DAILY.len().min(64) {
            let sid = POOL_DAILY[i] as usize;
            if sid < SKILL_NAMES.len() {
                POOL_DAILY_CS[i] = SKILL_CS[sid];
            }
        }
    }
    if POOL_WINE_CS[0].is_null() {
        for i in 0..POOL_WINE.len().min(32) {
            let sid = POOL_WINE[i] as usize;
            if sid < SKILL_NAMES.len() {
                POOL_WINE_CS[i] = SKILL_CS[sid];
            }
        }
    }
}

// 显示一行中文
unsafe fn text_zh(s: &str) {
    if let Ok(c) = alloc::ffi::CString::new(s) {
        forge::imgui::text_disabled(&c);
    }
}

unsafe fn combo_select(
    label: &core::ffi::CStr,
    current: &mut u8,
    items: &[*const core::ffi::c_char],
) {
    let preview = items.get(*current as usize).copied().filter(|ptr| !ptr.is_null())
        .map(|ptr| core::ffi::CStr::from_ptr(ptr))
        .unwrap_or(c"请选择");
    let flags = forge::sys::imgui::ImGuiSelectableFlags::None;
    let size = ImVec2::new(0.0, 0.0);
    if forge::imgui::begin_combo(label, preview, forge::sys::imgui::ImGuiComboFlags::None) {
        for (i, &item) in items.iter().enumerate() {
            if !item.is_null() {
                forge::imgui::push_id(forge::imgui::Id::Int(i as u32));
                let mut selected = i == *current as usize;
                if forge::imgui::selectable_toggle(core::ffi::CStr::from_ptr(item), &mut selected, flags, size) {
                    *current = i as u8;
                }
                forge::imgui::pop_id();
            }
        }
        forge::imgui::end_combo();
    }
}

#[derive(Clone, Copy)]
struct MealPreset {
    meal: u8,
    combo: u8,
    skills: [u8; 3],
}

impl MealPreset {
    const EMPTY: Self = Self {
        meal: UNSELECTED,
        combo: UNSELECTED,
        skills: [UNSELECTED; 3],
    };

    fn read(config: &mut Config, index: usize) -> Option<Self> {
        let (enabled, meal, combo, first, second, third) = get_slot(config, index);
        (*enabled).then_some(Self {
            meal: *meal,
            combo: *combo,
            skills: [*first, *second, *third],
        })
    }

    fn write(self, config: &mut Config, index: usize) {
        let (enabled, meal, combo, first, second, third) = get_slot(config, index);
        (*enabled, *meal, *combo, *first, *second, *third) =
            (true, self.meal, self.combo, self.skills[0], self.skills[1], self.skills[2]);
    }
}

struct Editor {
    draft: MealPreset,
    selected: Option<usize>,
    rename: [u8; 128],
}

static mut EDITOR: Editor = Editor {
    draft: MealPreset::EMPTY,
    selected: None,
    rename: [0; 128],
};

unsafe fn render_editor(draft: &mut MealPreset) {
    let old_meal = draft.meal;
    combo_select(c"猫饭", &mut draft.meal, &*core::ptr::addr_of!(MEAL_CS));
    if draft.meal != old_meal {
        draft.combo = UNSELECTED;
        draft.skills = [UNSELECTED; 3];
    }
    if draft.meal as usize >= MEAL_NAME_COUNT {
        return;
    }

    let mut indices = [0u8; 32];
    let count = combos_for_group(meal_group(draft.meal as usize), &mut indices);
    let indices = &indices[..count];
    let mut labels = [core::ptr::null(); 32];
    for (label, index) in labels.iter_mut().zip(indices) {
        *label = COMBO_CS[*index as usize];
    }
    let mut selection = indices.iter().position(|&id| id == draft.combo)
        .map_or(UNSELECTED, |index| index as u8);
    combo_select(c"酱汁口味", &mut selection, &labels[..count]);
    let Some(&combo) = indices.get(selection as usize) else {
        return;
    };
    if draft.combo != combo {
        draft.combo = combo;
        draft.skills = [UNSELECTED; 3];
    }

    for (index, &skill) in COMBOS[combo as usize].slots.iter().enumerate() {
        let (label, pool) = match skill {
            0 => continue,
            0x42 => (c"每日随机", &POOL_DAILY_CS[..POOL_DAILY.len()]),
            0x43 => (c"酒每日随机", &POOL_WINE_CS[..POOL_WINE.len()]),
            fixed => {
                text_zh(&alloc::format!("固定技能  {}", SKILL_NAMES[fixed as usize]));
                continue;
            }
        };
        forge::imgui::push_id(forge::imgui::Id::Int(index as u32));
        combo_select(label, &mut draft.skills[index], pool);
        forge::imgui::pop_id();
    }
}

fn persist(config: &mut Config, mut next: Config, message: &str) -> bool {
    let (ok, status) = match save_config(&mut next) {
        Ok(()) => {
            *config = next;
            native::publish(config);
            (true, alloc::string::String::from(message))
        }
        Err(error) => (false, error),
    };
    unsafe { set_status(&status) };
    ok
}

#[forge::entry]
fn main_entry() {
    unsafe {
        info!("[custom-meals] 已加载");
        build_name_tables();
        load_config();
        native::publish(&mut *core::ptr::addr_of_mut!(CONFIG));
        NATIVE_MENU_READY.store(native::install(), core::sync::atomic::Ordering::Release);
    }
}

#[forge::imgui_render]
fn render_menu() {
    unsafe {
        if !forge::imgui::tree_node(c"猫饭组合") {
            return;
        }
        let config = &mut *core::ptr::addr_of_mut!(CONFIG);
        let editor = &mut *core::ptr::addr_of_mut!(EDITOR);
        let size = ImVec2::new(0.0, 0.0);
        if !NATIVE_MENU_READY.load(core::sync::atomic::Ordering::Acquire) {
            text_zh("当前游戏版本无法接入原版点餐");
        }
        render_editor(&mut editor.draft);

        if forge::imgui::button(c"另存为组合", size) {
            let mut next = config.clone();
            compact_presets(&mut next);
            if let Some(index) = (0..16).find(|&i| MealPreset::read(&mut next, i).is_none()) {
                editor.draft.write(&mut next, index);
                preset_name(&mut next, index).clear();
                if persist(config, next, "已保存新组合") {
                    editor.selected = Some(index);
                }
            } else {
                set_status("已保存 16 套组合，选中一套即可更新");
            }
        }
        if let Some(index) = editor.selected {
            forge::imgui::same_line(0.0, 8.0);
            if forge::imgui::button(c"更新所选", size) {
                let mut next = config.clone();
                editor.draft.write(&mut next, index);
                persist(config, next, "已更新组合");
            }
        }
        forge::imgui::same_line(0.0, 8.0);
        if forge::imgui::button(c"新建", size) {
            *editor = Editor { draft: MealPreset::EMPTY, selected: None, rename: [0; 128] };
            set_status("");
        }
        let status = &*core::ptr::addr_of!(STATUS);
        if !status.is_empty() {
            text_zh(status);
        }

        forge::imgui::separator();
        if forge::imgui::tree_node(c"保存的组合") {
            render_saved_presets(config, editor);
            forge::imgui::tree_pop();
        }
        forge::imgui::tree_pop();
    }
}

fn compact_presets(config: &mut Config) {
    let mut destination = 0;
    for source in 0..16 {
        let Some(preset) = MealPreset::read(config, source) else { continue };
        if destination != source {
            preset.write(config, destination);
            *preset_name(config, destination) = core::mem::take(preset_name(config, source));
            *get_slot(config, source).0 = false;
        }
        destination += 1;
    }
}

fn move_preset(config: &mut Config, editor: &mut Editor, from: usize, to: usize) {
    let mut next = config.clone();
    let Some(current) = MealPreset::read(&mut next, from) else { return };
    let Some(other) = MealPreset::read(&mut next, to) else { return };
    current.write(&mut next, to);
    other.write(&mut next, from);
    let name = core::mem::take(preset_name(&mut next, from));
    *preset_name(&mut next, from) = core::mem::take(preset_name(&mut next, to));
    *preset_name(&mut next, to) = name;
    if persist(config, next, "已保存排序") {
        editor.selected = Some(to);
    }
}

unsafe fn render_saved_presets(config: &mut Config, editor: &mut Editor) {
    use forge::imgui;
    use forge::sys::imgui::{ImGuiInputTextFlags, ImGuiPopupFlags, ImGuiSelectableFlags, ImGuiWindowFlags};

    let size = ImVec2::new(0.0, 0.0);
    let mut order = [0; 16];
    let mut count = 0;
    for index in 0..16 {
        let Some(preset) = MealPreset::read(config, index) else { continue };
        order[count] = index;
        count += 1;
        let meal = MEAL_NAMES.get(preset.meal as usize).unwrap_or(&"未识别猫饭");
        let custom = preset_name(config, index);
        let custom = if custom.is_empty() { *meal } else { custom.as_str() };
        // ImGui treats a pair of ASCII number signs in a label as the ID delimiter.
        let custom_visible = custom.replace('#', "＃");
        let mut details = String::from(*meal);
        if let Some(combo) = COMBOS.get(preset.combo as usize) {
            use core::fmt::Write;
            let _ = write!(details, " · {} {}", combo.sauce_name, combo.taste_name);
            for (&slot, choice) in combo.slots.iter().zip(preset.skills) {
                let skill = match slot {
                    0 => None,
                    0x42 => POOL_DAILY.get(choice as usize).copied(),
                    0x43 => POOL_WINE.get(choice as usize).copied(),
                    fixed => Some(fixed),
                };
                if let Some(name) = skill.and_then(|id| SKILL_NAMES.get(id as usize)) {
                    let _ = write!(details, " · {name}");
                }
            }
        }
        let title = alloc::ffi::CString::new(alloc::format!(
            "{count:02}  {custom_visible}  |  {details}###preset{index}"
        )).unwrap_or_default();
        let mut selected = editor.selected == Some(index);
        if imgui::selectable_toggle(&title, &mut selected, ImGuiSelectableFlags::None, size) {
            editor.draft = preset;
            editor.selected = Some(index);
            set_status("");
        }
    }
    if count == 0 {
        text_zh("暂无组合");
    }
    let Some(index) = editor.selected else { return };
    let Some(position) = order[..count].iter().position(|&item| item == index) else { return };

    if position > 0 {
        if imgui::button(c"上移", size) {
            move_preset(config, editor, index, order[position - 1]);
        }
        imgui::same_line(0.0, 8.0);
    }
    if position + 1 < count {
        if imgui::button(c"下移", size) {
            move_preset(config, editor, index, order[position + 1]);
        }
        imgui::same_line(0.0, 8.0);
    }
    if imgui::button(c"重命名", size) {
        editor.rename.fill(0);
        let current = preset_name(config, index);
        let end = current.floor_char_boundary(current.len().min(editor.rename.len() - 1));
        editor.rename[..end].copy_from_slice(&current.as_bytes()[..end]);
        imgui::open_popup(c"重命名组合", ImGuiPopupFlags::None);
    }
    imgui::same_line(0.0, 8.0);
    if imgui::button(c"删除所选组合", size) {
        imgui::open_popup(c"确认删除组合", ImGuiPopupFlags::None);
    }
    if imgui::begin_popup_modal(c"重命名组合", None, ImGuiWindowFlags::None) {
        imgui::input_text(c"名称", &mut editor.rename, ImGuiInputTextFlags::None);
        if imgui::button(c"保存名称", size) {
            let end = editor.rename.iter().position(|&byte| byte == 0).unwrap_or(editor.rename.len());
            if let Some(name) = core::str::from_utf8(&editor.rename[..end]).ok().filter(|name| !name.contains(['\r', '\n'])) {
                let mut next = config.clone();
                *preset_name(&mut next, index) = String::from(name.trim());
                if persist(config, next, "已保存名称") {
                    imgui::close_current_popup();
                }
            }
        }
        imgui::same_line(0.0, 8.0);
        if imgui::button(c"取消", size) {
            imgui::close_current_popup();
        }
        imgui::end_popup();
    }
    if imgui::begin_popup_modal(c"确认删除组合", None, ImGuiWindowFlags::None) {
        text_zh("删除当前选中的组合？");
        if imgui::button(c"删除", size) {
            let mut next = config.clone();
            *get_slot(&mut next, index).0 = false;
            preset_name(&mut next, index).clear();
            compact_presets(&mut next);
            if persist(config, next, "已删除组合") {
                editor.selected = None;
            }
            imgui::close_current_popup();
        }
        imgui::same_line(0.0, 8.0);
        if imgui::button(c"取消", size) {
            imgui::close_current_popup();
        }
        imgui::end_popup();
    }
}
