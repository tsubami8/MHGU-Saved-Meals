use core::sync::atomic::{AtomicBool, Ordering};

use super::{Config, MealPreset, COMBOS, MAX_PRESETS, MEAL_NAMES, POOL_DAILY, POOL_WINE};

const INPUT_SLOT: u32 = 0x183931c;
const KITCHEN_SLOT: u32 = 0x18391c4;
const SAVED_LABEL: &[u8] = "保存的组合\0".as_bytes();
const EMPTY_LABEL: &[u8] = b"\0";
const SAUCE_LIST_CAPACITY: usize = 68;
const SAUCE_ROW_COUNT: usize = 8;
const SAUCE_FIRST_ROW: u32 = 8;
const _: () = assert!(MAX_PRESETS <= SAUCE_LIST_CAPACITY);

#[derive(Clone, Copy)]
struct NativePreset {
    meal: u8,
    combo: u8,
    skills: [u8; 3],
    name: [u8; 128],
}

const EMPTY: NativePreset = NativePreset { meal: 0, combo: 0, skills: [0; 3], name: [0; 128] };
static SNAPSHOT_LOCK: AtomicBool = AtomicBool::new(false);
static mut PUBLISHED: ([NativePreset; MAX_PRESETS], usize, u32) = ([EMPTY; MAX_PRESETS], 0, 0);

pub(super) fn publish(config: &mut Config) {
    let mut recipes = [EMPTY; MAX_PRESETS];
    let mut count = 0;
    for index in 0..MAX_PRESETS {
        let Some(preset) = MealPreset::read(config, index) else { continue };
        let Some(combo) = COMBOS.get(preset.combo as usize) else { continue };
        let Some(meal) = MEAL_NAMES.get(preset.meal as usize) else { continue };
        if combo.group != super::meal_group(preset.meal as usize) {
            continue;
        }
        let mut skills = [0; 3];
        let mut valid = true;
        for (index, &slot) in combo.slots.iter().enumerate() {
            let skill = match slot {
                0x42 => POOL_DAILY.get(preset.skills[index] as usize).copied(),
                0x43 => POOL_WINE.get(preset.skills[index] as usize).copied(),
                fixed => Some(fixed),
            };
            if let Some(value) = skill {
                skills[index] = value as u8;
            } else {
                valid = false;
            }
        }
        if !valid { continue; }
        let name = super::preset_name(config, index);
        let name = if name.is_empty() { *meal } else { name.as_str() };
        let mut recipe = NativePreset { meal: preset.meal, combo: preset.combo, skills, name: [0; 128] };
        let end = name.floor_char_boundary(name.len().min(recipe.name.len() - 1));
        recipe.name[..end].copy_from_slice(&name.as_bytes()[..end]);
        recipes[count] = recipe;
        count += 1;
    }
    while SNAPSHOT_LOCK.swap(true, Ordering::Acquire) { core::hint::spin_loop(); }
    unsafe { PUBLISHED = (recipes, count, PUBLISHED.2.wrapping_add(1)) };
    SNAPSHOT_LOCK.store(false, Ordering::Release);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Screen { Root, List, Method, PreparePayment, Payment }

#[derive(Clone, Copy)]
struct DishSelection {
    dish: u8,
    sauce: u8,
    dish_filter: u8,
    sauce_filter: u8,
    sauce_group: u8,
}

impl DishSelection {
    fn read(menu: u32) -> Self {
        Self {
            dish: read8(menu, 0x13c),
            sauce: read8(menu, 0x13d),
            dish_filter: read8(menu, 0x140),
            sauce_filter: read8(menu, 0x141),
            sauce_group: read8(menu, 0x142),
        }
    }

    fn restore(self, menu: u32) {
        if read8(menu, 0x140) != self.dish_filter {
            rebuild_dish_list(menu, self.dish_filter);
        }
        write8(menu, 0x13c, self.dish.min(read8(menu, 0x138).saturating_sub(1)));
        write8(menu, 0x13d, self.sauce);
        write8(menu, 0x141, self.sauce_filter);
        write8(menu, 0x142, self.sauce_group);
    }
}

struct Session {
    menu: u32,
    screen: Screen,
    root: [[u32; 2]; 4],
    recipes: [NativePreset; MAX_PRESETS],
    count: usize,
    revision: u32,
    selected: usize,
    returning_to_root: bool,
    order: NativePreset,
    patch: Option<(u32, [u8; 3])>,
    dish_selection: Option<DishSelection>,
}

static mut SESSION: Session = Session {
    menu: 0, screen: Screen::Root, root: [[0; 2]; 4],
    recipes: [EMPTY; MAX_PRESETS], count: 0, revision: 0, selected: 0, order: EMPTY,
    returning_to_root: false, patch: None, dish_selection: None,
};

fn read8(object: u32, offset: u32) -> u8 {
    unsafe { ((object + offset) as *const u8).read_volatile() }
}

fn read32(object: u32, offset: u32) -> u32 {
    unsafe { ((object + offset) as *const u32).read_volatile() }
}

fn write8(object: u32, offset: u32, value: u8) {
    unsafe { ((object + offset) as *mut u8).write_volatile(value) };
}

fn write16(object: u32, offset: u32, value: u16) {
    unsafe { ((object + offset) as *mut u16).write_volatile(value) };
}

fn write32(object: u32, offset: u32, value: u32) {
    unsafe { ((object + offset) as *mut u32).write_volatile(value) };
}

macro_rules! game {
    ($offset:literal, $signature:ty) => {{
        let address = forge::mem::text_addr() + $offset;
        unsafe { core::mem::transmute::<u32, $signature>(address) }
    }};
}

fn kitchen() -> u32 {
    read32(read32(forge::mem::text_addr(), KITCHEN_SLOT), 0)
}

fn sound(id: u32) {
    game!(0x54f260, extern "C" fn(u32, u32))(0, id);
}

fn snapshot(session: &mut Session, force: bool) -> bool {
    while SNAPSHOT_LOCK.swap(true, Ordering::Acquire) { core::hint::spin_loop(); }
    let revision = unsafe { PUBLISHED.2 };
    let changed = force || revision != session.revision;
    if changed {
        (session.recipes, session.count, session.revision) = unsafe { PUBLISHED };
    }
    SNAPSHOT_LOCK.store(false, Ordering::Release);
    changed
}

fn row(menu: u32, index: usize, [state, name]: [u32; 2]) {
    let offset = 0x40 + 8 * index as u32;
    write32(menu, offset, state);
    write32(menu, offset + 4, name);
}

fn cursor(menu: u32, count: usize, selected: usize) {
    write8(menu, 0x85, selected as u8);
    write8(menu, 0x86, count as u8);
    write8(menu, 0x8c, count as u8);
}

fn original_rows(session: &Session) {
    for (index, entry) in session.root.iter().copied().enumerate() {
        row(session.menu, index, entry);
    }
}

fn root_rows(session: &Session, selected: usize) {
    let menu = session.menu;
    row(menu, 0, session.root[0]);
    row(menu, 1, [
        if session.count == 0 { 2 } else { session.root[0][0] },
        SAVED_LABEL.as_ptr() as u32,
    ]);
    for index in 1..4 { row(menu, index + 1, session.root[index]); }
    write16(menu, 0x88, 0);
    cursor(menu, 5, selected.min(4));
}

fn meal_unlocked(meal: u8) -> bool {
    let kitchen = kitchen();
    kitchen != 0 && game!(0x1a6340, extern "C" fn(u32, u32) -> u32)(kitchen, meal.into()) == 1
}

fn find(menu: u32, pointer: u32, count: u32, target: u8) -> Option<u8> {
    let address = read32(menu, pointer);
    if address == 0 { return None; }
    (0..read8(menu, count).min(102)).find(|&index| read8(address, index as u32) == target)
}

fn restore_patch(session: &mut Session) {
    if let Some((address, original)) = session.patch.take() {
        for (i, value) in original.into_iter().enumerate() {
            write8(address, i as u32, value);
        }
    }
}

fn patch_preset(session: &mut Session, preset: NativePreset) {
    restore_patch(session);
    let address = kitchen() + 0x24 + 3 * u32::from(preset.combo);
    let old = [read8(address, 0), read8(address, 1), read8(address, 2)];
    for (index, &slot) in COMBOS[preset.combo as usize].slots.iter().enumerate() {
        if slot == 0x42 || slot == 0x43 {
            write8(address, index as u32, preset.skills[index]);
        }
    }
    session.patch = Some((address, old));
}

fn rebuild_dish_list(menu: u32, filter: u8) {
    write8(menu, 0x140, filter);
    game!(0x735e6c, extern "C" fn(u32))(menu);
}

fn restore_selection(session: &mut Session) {
    restore_patch(session);
    if let Some(selection) = session.dish_selection.take() {
        selection.restore(session.menu);
    }
}

fn close_list(session: &mut Session) {
    restore_selection(session);
    session.screen = Screen::Root;
    session.returning_to_root = true;
    write8(session.menu, 0x13b, 0);
    write8(session.menu, 4, 0);
}

fn prepare_preview(session: &mut Session) {
    let menu = session.menu;
    let Some(&preset) = session.recipes.get(session.selected).filter(|_| session.count > 0) else { return };
    let dish = find(menu, 0x128, 0x138, preset.meal);
    write8(menu, 0x13c, dish.unwrap_or(read8(menu, 0x138)));
    write8(menu, 0x10c, if dish.is_some() { preset.meal } else { 0xff });
    write8(menu, 0x10d, 1);
    patch_preset(session, preset);
}

fn refresh_list(session: &mut Session) {
    let menu = session.menu;
    session.selected = session.selected.min(session.count.saturating_sub(1));
    let combos = read32(menu, 0x12c);
    for (index, preset) in session.recipes[..session.count].iter().enumerate() {
        write8(combos, index as u32, preset.combo);
    }
    write8(menu, 0x139, session.count as u8);
    game!(0x54ee34, extern "C" fn(u32, u32, u32))(menu + 0x78, session.count.max(1) as u32, 3);
    let width = read8(menu, 0x86).max(1) as usize;
    write16(menu, 0x88, (session.selected / width) as u16);
    write8(menu, 0x85, (session.selected % width) as u8);
    write8(menu, 0x13d, session.selected as u8);
    write8(menu, 0x102, (session.selected % width) as u8);
    write8(menu, 0x103, 1);
    write8(menu, 0x104, (session.selected / width * width) as u8);
    write8(menu, 0x105, 1);
    prepare_preview(session);
}

#[forge::hook(offset = 0x7318e0)]
fn open_menu(menu: u32) {
    let session = unsafe { &mut *core::ptr::addr_of_mut!(SESSION) };
    let returning_to_root = core::mem::take(&mut session.returning_to_root) && session.menu == menu;
    let method = session.menu == menu && session.screen == Screen::Method;
    restore_patch(session);
    if !method {
        if session.menu == menu {
            restore_selection(session);
        } else {
            session.dish_selection = None;
        }
        session.menu = menu;
        session.screen = Screen::Root;
        snapshot(session, true);
    }
    original!(menu);
    for (i, entry) in session.root.iter_mut().enumerate() {
        *entry = [read32(menu, 0x40 + i as u32 * 8), read32(menu, 0x44 + i as u32 * 8)];
    }
    let selected = read8(menu, 0x13b) as usize;
    if method {
        cursor(menu, 3, selected.min(2));
    } else {
        let selected = if returning_to_root { 1 } else { selected + usize::from(selected > 0) };
        root_rows(session, selected);
        if returning_to_root {
            game!(0x734d74, extern "C" fn(u32, i32))(menu, 7);
        }
    }
}

#[forge::hook(offset = 0x731cdc)]
fn menu_input(menu: u32) {
    let session = unsafe { &mut *core::ptr::addr_of_mut!(SESSION) };
    if session.menu != menu {
        original!(menu);
        return;
    }
    let input = read32(read32(forge::mem::text_addr(), INPUT_SLOT), 0);
    let pressed = read32(input, 0x6bfc);
    let selected = read8(menu, 0x85) as usize;
    let confirm = pressed & 0x2000 != 0 && pressed & 0x4000 == 0;
    if session.screen == Screen::Method {
        if pressed & 0x4000 != 0 {
            sound(2);
            session.screen = Screen::List;
            write8(menu, 4, 6);
            return;
        }
        original!(menu);
        return;
    }
    if snapshot(session, false) {
        root_rows(session, selected);
    }
    if confirm && selected == 1 {
        if session.count == 0 || session.root[0][0] != 1 {
            sound(3);
            return;
        }
        session.dish_selection = Some(DishSelection::read(menu));
        session.selected = 0;
        session.screen = Screen::List;
        cursor(menu, 4, 0);
        original!(menu);
        return;
    }
    if confirm {
        let native = selected.saturating_sub(usize::from(selected > 1)).min(3);
        original_rows(session);
        cursor(menu, 4, native);
        original!(menu);
        // The ticket dialog uses the native choice in 0x13b. Its backdrop
        // still draws the home menu from the rows and the display cursor.
        if matches!(read8(menu, 4), 1 | 2) {
            root_rows(session, selected);
        }
        return;
    }
    original!(menu);
}

#[forge::hook(offset = 0x731f48)]
fn open_dishes(menu: u32) {
    original!(menu);
    let session = unsafe { &mut *core::ptr::addr_of_mut!(SESSION) };
    if session.menu == menu {
        match session.screen {
            Screen::List => write8(menu, 4, 6),
            Screen::Method => {
                session.screen = Screen::PreparePayment;
                write8(menu, 4, 6);
            }
            _ => {}
        }
    }
}

#[forge::hook(offset = 0x732208)]
fn open_sauces(menu: u32) {
    let session = unsafe { &mut *core::ptr::addr_of_mut!(SESSION) };
    if session.menu != menu || session.screen == Screen::Root {
        original!(menu);
        return;
    }
    if session.screen == Screen::Payment {
        // Both native payment menus return through the sauce initializer.
        // Reopen the saved meal's method menu with the previous choice.
        session.screen = Screen::Method;
        write8(menu, 4, 0);
        return;
    }
    restore_patch(session);
    if read8(menu, 0x140) != 0 {
        rebuild_dish_list(menu, 0);
    }
    let preset = if session.screen == Screen::PreparePayment {
        session.order
    } else {
        snapshot(session, false);
        session.selected = session.selected.min(session.count.saturating_sub(1));
        session.recipes[session.selected]
    };
    let dish = find(menu, 0x128, 0x138, preset.meal);
    // The vanilla initializer reads the dish array even when the preview is empty.
    write8(menu, 0x13c, dish.unwrap_or(0));
    write8(menu, 0x13d, 0);
    write8(menu, 0x141, 0);
    original!(menu);
    if session.screen == Screen::List {
        refresh_list(session);
        // Clear the guide after the stock sauce initializer adds Sort and Help.
        game!(0x65e794, extern "C" fn(i32, u32))(-1, 0);
        game!(0x65e5bc, extern "C" fn(u32, u32, u32, u32, u32, u32))(4, 1, 0x13, 17, 0, 0);
        return;
    }
    if let Some(position) = dish.and_then(|_| find(menu, 0x12c, 0x139, preset.combo)) {
        patch_preset(session, preset);
        write8(menu, 0x13d, position);
        session.screen = Screen::Payment;
        let kitchen = kitchen();
        let ticket = read8(kitchen, 0x1d) != 0 || read8(kitchen, 0x1e) != 0;
        write8(menu, 4, if ticket { 10 } else { 8 });
    } else {
        session.screen = Screen::List;
        write8(menu, 4, 6);
    }
}

#[forge::hook(offset = 0x7323f8)]
fn sauce_input(menu: u32) {
    let session = unsafe { &mut *core::ptr::addr_of_mut!(SESSION) };
    if session.menu != menu || session.screen != Screen::List {
        original!(menu);
        return;
    }
    if snapshot(session, false) {
        if session.count == 0 {
            close_list(session);
            return;
        }
        refresh_list(session);
    }
    let input = read32(read32(forge::mem::text_addr(), INPUT_SLOT), 0);
    let pressed = read32(input, 0x6bfc);
    if pressed & 0x4000 != 0 {
        original!(menu);
        close_list(session);
        return;
    }
    if pressed & 0x2000 != 0 {
        if session.selected >= session.count || !meal_unlocked(session.recipes[session.selected].meal) {
            sound(3);
            return;
        }
        // Run the native confirm sound, then show the payment-method choices.
        original!(menu);
        session.order = session.recipes[session.selected];
        restore_patch(session);
        session.screen = Screen::Method;
        write8(menu, 0x13b, 0);
        write8(menu, 4, 0);
        return;
    }
    if pressed & 0x1000 == 0 {
        original!(menu);
        let selected = read8(menu, 0x13d) as usize;
        if selected != session.selected && selected < session.count {
            session.selected = selected;
            prepare_preview(session);
        }
    }
}

#[forge::hook(offset = 0x736534)]
fn sauce_name(menu: u32, index: i32) -> u32 {
    let session = unsafe { &*core::ptr::addr_of!(SESSION) };
    if menu == session.menu && session.screen == Screen::List {
        let index = if index < 0 { session.selected } else { index as usize };
        return if index < session.count {
            session.recipes[index].name.as_ptr() as u32
        } else {
            EMPTY_LABEL.as_ptr() as u32
        };
    }
    original!(menu, index)
}

#[forge::hook(offset = 0x736594)]
fn sauce_suffix(menu: u32, index: i32) -> u32 {
    let session = unsafe { &*core::ptr::addr_of!(SESSION) };
    if menu == session.menu && session.screen == Screen::List {
        return EMPTY_LABEL.as_ptr() as u32;
    }
    original!(menu, index)
}

#[forge::hook(offset = 0x5bf7d0)]
fn set_list_layout(gui: u32) {
    original!(gui);
    let session = unsafe { &*core::ptr::addr_of!(SESSION) };
    if read32(gui, 0x5c) == session.menu && session.screen == Screen::List {
        let set_text = game!(0x56e808, extern "C" fn(u32, u32, u32, u32));
        set_text(gui, 5, 3, SAVED_LABEL.as_ptr() as u32);
        let set_visible = game!(0x54533c, extern "C" fn(u32, u32, u32));
        let layout = read32(gui, 0x24);
        set_visible(layout, 0x17, 0);
        set_visible(layout, 0x1b, 0);
    }
}

#[forge::hook(offset = 0x5c0250)]
fn draw_list_rows(gui: u32) {
    original!(gui);
    let session = unsafe { &*core::ptr::addr_of!(SESSION) };
    if read32(gui, 0x5c) != session.menu || session.screen != Screen::List {
        return;
    }
    let display = read32(gui, 0x4c);
    if read8(display, 0) != 2 {
        return;
    }
    let first = read8(display, 4) as usize;
    let selected = read8(display, 2) as usize;
    let text_palette = game!(0x550354, extern "C" fn(u32, u32, u32, u32) -> u32);
    let color_text = game!(0x56e6fc, extern "C" fn(u32, u32, u32, u32));
    for (row, preset) in session.recipes[..session.count].iter().skip(first).take(SAUCE_ROW_COUNT).enumerate() {
        if !meal_unlocked(preset.meal) {
            // Use the unavailable-item palette from the game's other canteen rows.
            let palette = text_palette(0, u32::from(row == selected), 0, 0);
            color_text(gui, SAUCE_FIRST_ROW + row as u32, 2, palette);
        }
    }
}

#[forge::hook(offset = 0x1a5d5c)]
fn finish_meal(kitchen: u32, dish: i32, combo: i32, context: u32) {
    original!(kitchen, dish, combo, context);
    restore_patch(unsafe { &mut *core::ptr::addr_of_mut!(SESSION) });
}

#[forge::hook(offset = 0x734d74)]
fn show_hint(menu: u32, message: i32) {
    let message = if read8(menu, 4) == 1 && read8(menu, 0x86) == 5 {
        match message { 7 => 6, 8..=10 => message - 1, _ => message }
    } else {
        message
    };
    original!(menu, message);
}

pub(super) fn install() -> bool {
    let base = forge::mem::text_addr();
    for (offset, expected) in [
        (0x7318e0, 0xe92d4bf0), (0x731cdc, 0xe92d4010), (0x731f48, 0xe92d48f0),
        (0x732208, 0xe92d41f0), (0x7323f8, 0xe92d4010), (0x736534, 0xe3510000),
        (0x736594, 0xe92d4010), (0x5bf7d0, 0xe92d4ff0), (0x5c0250, 0xe92d4ff0), (0x735e6c, 0xe92d4ff0),
        (0x1a5d5c, 0xe92d47f0), (0x1a6340, 0xe92d41f0), (0x734d74, 0xe92d4830),
    ] {
        if read32(base, offset) != expected { return false; }
    }
    let _ = forge::install_hook!(base, open_menu);
    let _ = forge::install_hook!(base, menu_input);
    let _ = forge::install_hook!(base, open_dishes);
    let _ = forge::install_hook!(base, open_sauces);
    let _ = forge::install_hook!(base, sauce_input);
    let _ = forge::install_hook!(base, sauce_name);
    let _ = forge::install_hook!(base, sauce_suffix);
    let _ = forge::install_hook!(base, set_list_layout);
    let _ = forge::install_hook!(base, draw_list_rows);
    let _ = forge::install_hook!(base, finish_meal);
    let _ = forge::install_hook!(base, show_hint);
    true
}
