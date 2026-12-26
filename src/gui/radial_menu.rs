use crate::gamepad::radial::{RadialAction, RadialPage, SLOTS, Slot};
use crate::gamepad::settings::STORE;
use crate::gui::options::{
    BIG_W, COLUMN_STEP, COLUMN_W, GRID_LEFT_OFFSET, LAYOUT, ROW_H, ROW_INSET, draw_scrollbar,
    draw_title, masked_input, row_visible, scroll_input,
};
use crate::gui::painter::Painter;
use crate::gui::tooltip::label;
use crate::gui::widgets::{Button, FOOTER_W, WIDGET_HEIGHT, centered_row_x};
use crate::gui::{GuiState, Screen, ScreenCtx};
use crate::lang::{tr, trf};
use crate::text::LINE_HEIGHT;

const Y_ROW_0: f32 = 0.0;
const Y_ROW_1: f32 = Y_ROW_0 + ROW_H;
const Y_ROW_2: f32 = Y_ROW_1 + ROW_H;
const Y_HEADER: f32 = Y_ROW_2 + ROW_H;
const HEADER_H: f32 = 2.0 * LINE_HEIGHT;
const Y_SLOTS: f32 = Y_HEADER + HEADER_H;
const SLOT_ROW_H: f32 = 20.0;
const SLOT_BUTTON_W: f32 = 190.0;
const SLOT_NAME_GAP: f32 = 8.0;
const LIST_PAD_BOTTOM: f32 = 4.0;
const CONTENT_H: f32 = Y_SLOTS + SLOTS as f32 * SLOT_ROW_H + LIST_PAD_BOTTOM;

const DIRECTIONS: [&str; SLOTS] = [
    "radial.direction.top",
    "radial.direction.top_right",
    "radial.direction.right",
    "radial.direction.bottom_right",
    "radial.direction.bottom",
    "radial.direction.bottom_left",
    "radial.direction.left",
    "radial.direction.top_left",
];

/// Slot choices in the order the editor cycles through them: empty, then every
/// action Torch knows in Horizon's own listing order.
fn cycle_slot(slot: &Slot, forward: bool) -> Slot {
    let choices: Vec<Slot> = std::iter::once(Slot::Empty)
        .chain(RadialAction::ALL.into_iter().map(Slot::Action))
        .collect();
    let at = choices.iter().position(|choice| choice == slot);
    let next = match (at, forward) {
        (Some(i), true) => (i + 1) % choices.len(),
        (Some(i), false) => (i + choices.len() - 1) % choices.len(),
        (None, true) => 1,
        (None, false) => choices.len() - 1,
    };
    choices[next].clone()
}

fn slot_label(slot: &Slot) -> String {
    if slot.is_empty() {
        tr!("radial.editor_empty").to_owned()
    } else {
        slot.caption().to_owned()
    }
}

pub fn draw(p: &mut Painter, state: &mut GuiState, ctx: &ScreenCtx) {
    draw_title(p, ctx, tr!("radial.editor_title"));
    let mut store = STORE.lock().unwrap();
    if state.radial_page >= store.radial.pages.len() {
        state.radial_page = store.radial.pages.len().saturating_sub(1);
    }
    let page_index = state.radial_page;

    let left = (ctx.vw / 2.0 - GRID_LEFT_OFFSET).floor();
    let (list_x, list_y, list_w, list_h) = LAYOUT.content_rect(ctx.vw, ctx.vh);
    scroll_input(
        &mut state.gamepad_scroll,
        &mut state.gamepad_scroll_drag,
        ctx,
        left,
        BIG_W,
        list_y,
        list_h,
        CONTENT_H,
    );
    let top = (list_y - state.gamepad_scroll).floor();
    let list_input = masked_input(
        ctx,
        (list_x, list_y, list_w, list_h),
        state.gamepad_scroll_drag.is_some(),
    );
    let list_ctx = &ctx.with_input(&list_input);
    let clip = p.push_clip(list_x, list_y, list_w, list_h);
    let cell = |column: f32, row_y: f32| (left + column * COLUMN_STEP, top + row_y + ROW_INSET);
    let mut changed = false;

    let pages = store.radial.pages.len();
    let (x, y) = cell(0.0, Y_ROW_0);
    let prev = Button::new(x, y, COLUMN_W, WIDGET_HEIGHT, tr!("radial.page.prev"));
    if pages > 1 && prev.draw(p, list_ctx) {
        let next = store.radial.next_page(page_index, false);
        state.radial_page = next;
        changed = true;
    }
    let (x, y) = cell(1.0, Y_ROW_0);
    let next = Button::new(x, y, COLUMN_W, WIDGET_HEIGHT, tr!("radial.page.next"));
    if pages > 1 && next.draw(p, list_ctx) {
        let at = store.radial.next_page(page_index, true);
        state.radial_page = at;
        changed = true;
    }
    let page_index = state.radial_page;

    let (x, y) = cell(0.0, Y_ROW_1);
    let add = Button {
        x,
        y,
        w: COLUMN_W,
        h: WIDGET_HEIGHT,
        label: tr!("gamepad.radial_add_page"),
        active: pages < crate::gamepad::radial::MAX_PAGES,
    };
    if add.draw(p, list_ctx) {
        state.radial_page = store.radial.add_page();
        changed = true;
    }
    let (x, y) = cell(1.0, Y_ROW_1);
    let delete = Button {
        x,
        y,
        w: COLUMN_W,
        h: WIDGET_HEIGHT,
        label: tr!("gamepad.radial_delete_page"),
        active: pages > 1,
    };
    if delete.draw(p, list_ctx) {
        state.radial_page = store.radial.delete_page(page_index);
        changed = true;
    }
    let page_index = state.radial_page;

    let (x, y) = cell(0.0, Y_ROW_2);
    let reset = Button::new(x, y, COLUMN_W, WIDGET_HEIGHT, tr!("gamepad.radial_reset_page"));
    if reset.draw(p, list_ctx) {
        store.radial.reset_page(page_index);
        changed = true;
    }
    let (x, y) = cell(1.0, Y_ROW_2);
    p.rounded_rect(x, y, COLUMN_W, WIDGET_HEIGHT, 2.0, 0x60000000);
    p.text_centered(
        &trf!("radial.editor_page_count", page_index + 1, store.radial.pages.len()),
        x + COLUMN_W / 2.0,
        y + 10.0,
        0xFFFFFF,
        true,
    );

    p.text_centered(
        tr!("radial.editor_hint"),
        ctx.vw / 2.0,
        top + Y_HEADER + HEADER_H - LINE_HEIGHT - ROW_INSET,
        0xFFFFFF,
        true,
    );

    let page: RadialPage = store.radial.page(page_index).clone();
    let button_x = left + BIG_W - SLOT_BUTTON_W;
    for slot in 0..SLOTS {
        let row_y = top + Y_SLOTS + slot as f32 * SLOT_ROW_H;
        if !row_visible(row_y, SLOT_ROW_H, list_y, list_h) {
            continue;
        }
        let direction = crate::lang::Key::lookup(DIRECTIONS[slot])
            .map_or(DIRECTIONS[slot], crate::lang::Key::get);
        let name = p.fit(direction, BIG_W - SLOT_BUTTON_W - SLOT_NAME_GAP);
        p.text_plain(&name, left, row_y + 6.0, 0xFFFFFF, true);

        let held = page.slot(slot);
        let label = p.fit(&slot_label(held), SLOT_BUTTON_W - 8.0).into_owned();
        let rect = (button_x, row_y, SLOT_BUTTON_W, SLOT_ROW_H);
        let mut picked = Button::new(rect.0, rect.1, rect.2, rect.3, &label).draw(p, list_ctx);
        if !picked && list_input.right_click && list_ctx.hovering(rect.0, rect.1, rect.2, rect.3)
        {
            picked = true;
        }
        if picked {
            let forward = !list_input.right_click;
            let raw = if forward {
                cycle_slot(held, true)
            } else {
                Slot::Empty
            };
            let target = store.radial.page_mut(page_index);
            target.slots[slot] = raw;
            changed = true;
        }
    }
    p.pop_clip(clip);
    draw_scrollbar(
        p,
        state.gamepad_scroll,
        left,
        BIG_W,
        list_y,
        list_h,
        CONTENT_H,
    );

    let footer_x = centered_row_x(ctx.vw, FOOTER_W);
    let footer_y = LAYOUT.footer_y(ctx.vh);
    let done = Button::new(
        footer_x,
        footer_y,
        FOOTER_W,
        WIDGET_HEIGHT,
        label!("gui.done"),
    );
    if done.draw(p, ctx) {
        state.nav = Some(Screen::GamepadSettings);
    }
    if changed {
        store.mark_unsaved();
    }
    if !ctx.input.left_down {
        store.flush();
    }
}
