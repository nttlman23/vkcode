//! Отрисовка.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::{Block, Clear, Paragraph, Widget};
use ratatui_image::sliced::{SignedPosition, SlicedImage};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::app::browse::PanelPlace;
use crate::app::shell::{Place, Split};
use crate::app::{App, TextArea};
use crate::buffer::Eol;
use crate::changes::Sign;
use crate::command::{Command, Mode};
use crate::dialog::{Dialog, Field, Menu};
use crate::files::Kind;
use crate::git::Status as GitStatus;
use crate::hyperlink;
use crate::layout;
use crate::mdline;
use crate::pane::MARGIN;
use crate::picker::Picker;
use crate::preview::Item;
use crate::settings::Item as Setting;
use crate::style::{Mark, Tone};

const BAR: Style = Style::new().add_modifier(Modifier::REVERSED);
const SELECTED: Style = Style::new().add_modifier(Modifier::REVERSED);
/// Пустые колонки между текстом просмотра и полосой прокрутки.
const BAR_GAP: u16 = 1;
/// Уже этого номера строк не показываются.
const MIN_TEXT_WIDTH: u16 = 20;
/// Совпадения поиска.
const MATCH: Style = Style::new().fg(Color::Black).bg(Color::Yellow);
const CURRENT_MATCH: Style = Style::new().fg(Color::Black).bg(Color::LightGreen);
/// Скобка у курсора и её пара.
const BRACKET: Style = Style::new().add_modifier(Modifier::BOLD.union(Modifier::UNDERLINED));
/// Наибольшее окно выбора: колонки и строки списка.
const PICKER_WIDTH: usize = 110;
const PICKER_ROWS: usize = 20;
/// В более длинных строках редактора совпадения не подсвечиваются.
const MATCH_MAX_LINE: usize = 64 * 1024;

pub fn draw(frame: &mut Frame, app: &mut App) {
    let [header, body, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    let screen = frame.area();
    frame.buffer_mut().set_style(screen, app.theme.base());

    let (body, strip) = split_guide(app, body);
    if let Some(strip) = strip {
        draw_guide(frame, app, strip);
    }

    // Консоль справа на всю высоту; слева от неё консоль внизу, а над ней
    // документ и панель.
    let middle = body;
    let (body, side) = split_console(app, Place::Side, body);
    app.prepare_console(Place::Side, side);
    let (body, split) = split_console(app, Place::Bottom, body);
    app.prepare_console(Place::Bottom, split);
    let work = body;
    let place = app.panel_place(work.width);
    let (panel, body) = match place {
        PanelPlace::Hidden => (None, work),
        PanelPlace::Full => (Some(work), work),
        PanelPlace::Side(width) => {
            let [panel, body] =
                Layout::horizontal([Constraint::Length(width), Constraint::Min(0)]).areas(work);
            (Some(panel), body)
        }
    };
    let covered = place == PanelPlace::Full;
    let panel_area = panel.map(|p| TextArea {
        x: p.x,
        y: p.y,
        width: p.width,
        height: p.height,
    });
    app.prepare_files(panel_area, body.x, covered, work.width);
    let places = app.place_groups(TextArea {
        x: body.x,
        y: body.y,
        width: body.width,
        height: body.height,
    });

    frame.render_widget(
        Paragraph::new(header_text(app, header.width)).style(BAR),
        header,
    );
    if let Some(panel) = panel {
        draw_files(frame, app, panel);
    }
    let focus = app.focused_group();
    let mut other_busy = false;
    if !covered {
        for place in &places {
            if let Some(bar) = place.bar {
                draw_tab_bar(frame, app, place.group, rect(bar));
            }
            let text = rect(place.text);
            if place.group == focus {
                draw_document(frame, app, text, true, true);
            } else {
                other_busy = app.with_group(place.group, |app| {
                    draw_document(frame, app, text, false, true);
                    app.own_busy()
                });
            }
        }
        if let Some(divider) = app.divider() {
            let dim = app.theme.style(Mark::tone(Tone::Dim));
            for y in divider.y..divider.y + divider.height {
                frame.buffer_mut().set_string(divider.x, y, "│", dim);
            }
        }
    } else if let Some(place) = places.iter().find(|p| p.group == focus) {
        // Панель закрывает текст, но он готов к её закрытию.
        draw_document(frame, app, rect(place.text), true, false);
    }
    app.set_other_busy(other_busy);
    for (place, split) in [(Place::Bottom, split), (Place::Side, side)] {
        if let Some(split) = split {
            draw_console(frame, app, place, split);
        }
    }
    match &app.dialog {
        Some(Dialog::Field(field)) => draw_field(frame, field, footer),
        Some(Dialog::Replace(_)) => {
            let text = format!(" {}", app.lang.strings().replace_hint);
            frame.render_widget(Paragraph::new(text).style(BAR), footer);
        }
        _ => frame.render_widget(Paragraph::new(footer_text(app)).style(BAR), footer),
    }
    let mut menu_rows = None;
    match &app.dialog {
        Some(Dialog::Menu(menu)) => {
            menu_rows = Some(draw_menu(frame, menu, middle, app.theme.base()));
        }
        Some(Dialog::Settings(p)) => draw_settings(frame, app, p.selected, middle),
        Some(Dialog::Pick(picker)) => {
            menu_rows = Some(draw_picker(frame, app, picker, middle));
        }
        _ if app.help => {
            let hidden = draw_help(frame, app, middle);
            app.set_help_hidden(hidden);
        }
        _ => {}
    }
    app.set_menu_rows(menu_rows);
}

/// Колонки слева от текста полосы знакомства: рамка и отступ.
const GUIDE_PAD: u16 = 2;

fn guide_text(app: &App, width: u16) -> Vec<String> {
    let Some(guide) = &app.guide else {
        return Vec::new();
    };
    let room = width.saturating_sub(2 * GUIDE_PAD).max(1);
    let text = guide.step().text(app.lang, &app.keymap);
    crate::guide::wrap(&text, room as usize)
}

/// Отделяет внизу полосу знакомства: она ничего не закрывает.
fn split_guide(app: &App, body: Rect) -> (Rect, Option<Rect>) {
    let Some(guide) = &app.guide else {
        return (body, None);
    };
    let rows = guide_text(app, body.width).len() + guide.step().tasks.len() + 2;
    let height = (rows as u16).min(body.height / 2);
    if height < 3 {
        return (body, None);
    }
    let [body, strip] =
        Layout::vertical([Constraint::Min(0), Constraint::Length(height)]).areas(body);
    (body, Some(strip))
}

fn draw_guide(frame: &mut Frame, app: &mut App, area: Rect) {
    let Some(guide) = &app.guide else { return };
    let s = app.lang.strings();
    let plain = app.theme.style(Mark::TEXT);
    let dim = app.theme.style(Mark::tone(Tone::Dim));
    let done = app.theme.style(Mark::tone(Tone::String));
    let strong = app.theme.style(Mark::tone(Tone::Heading).bold());

    let step = guide.step();
    let total = crate::guide::STEPS.len() - 1;
    let title = match guide.is_last() {
        true => format!(" {}: {} ", s.guide_title, step.title(app.lang)),
        false => format!(
            " {} {}/{total}: {} ",
            s.guide_title,
            guide.step + 1,
            step.title(app.lang)
        ),
    };
    let block = Block::bordered()
        .border_style(strong)
        .title(Line::styled(title, strong));
    frame.render_widget(block.style(app.theme.base()), area);

    let room = area.height.saturating_sub(2) as usize;
    let mut lines: Vec<Line> = Vec::new();
    // На низком экране важнее задания.
    let text = guide_text(app, area.width);
    if text.len() + step.tasks.len() <= room || step.tasks.is_empty() {
        lines.extend(text.into_iter().map(|l| Line::styled(l, plain)));
    }
    for (number, task) in step.tasks.iter().enumerate() {
        let (sign, style) = match number.cmp(&guide.done) {
            std::cmp::Ordering::Less => ("✓", done),
            std::cmp::Ordering::Equal => ("▸", strong),
            std::cmp::Ordering::Greater => ("·", dim),
        };
        let (key, text) = task.text(app.lang, &app.keymap);
        let key = if key.is_empty() {
            key
        } else {
            format!("{key}  ")
        };
        lines.push(Line::styled(format!("{sign} {key}{text}"), style));
    }
    let inner = Rect {
        x: area.x + GUIDE_PAD.min(area.width),
        y: area.y + 1,
        width: area.width.saturating_sub(2 * GUIDE_PAD),
        height: room as u16,
    };
    frame.render_widget(Paragraph::new(lines), inner);

    // Клавиши на нижней рамке, по ним можно и щёлкнуть.
    let next = match guide.is_ready() {
        true if guide.is_last() => s.guide_stop,
        true => s.guide_next,
        false => s.guide_skip_step,
    };
    let stop = match app.console_focused() {
        true => format!(" × {} ", s.guide_stop.to_lowercase()),
        false => format!(" Esc: {} ", s.guide_stop.to_lowercase()),
    };
    let labels = [format!(" Ctrl+U: {} ", next.to_lowercase()), stop];
    let styles = match guide.is_ready() {
        true => [strong.patch(SELECTED), dim],
        false => [plain, dim],
    };
    let only = guide.is_last();
    // Клавиши открытого окна не для знакомства.
    let covered = app.dialog.is_some() || app.help;
    let y = area.y + area.height - 1;
    let end = area.x + area.width.saturating_sub(1);
    let mut x = area.x + GUIDE_PAD;
    let mut buttons = [TextArea::default(); 2];
    for (index, (label, style)) in labels.iter().zip(styles).enumerate() {
        let width = label.width() as u16;
        if covered || x + width > end || (only && index > 0) {
            break;
        }
        frame.buffer_mut().set_string(x, y, label, style);
        buttons[index] = TextArea {
            x,
            y,
            width,
            height: 1,
        };
        x += width + 1;
    }
    app.set_guide_buttons(buttons);
}

fn rect(a: TextArea) -> Rect {
    Rect {
        x: a.x,
        y: a.y,
        width: a.width,
        height: a.height,
    }
}

/// Строка вкладок половины: выбранная выделена, в половине в фокусе ярче.
fn draw_tab_bar(frame: &mut Frame, app: &App, group: usize, bar: Rect) {
    let titles = app.tab_titles(group);
    let focused = group == app.focused_group();
    let dim = app.theme.style(Mark::tone(Tone::Dim));
    let buf = frame.buffer_mut();
    buf.set_style(bar, dim);
    let placed = crate::app::tabs::lay_out(&titles, bar.x, bar.width);
    for (place, text) in placed {
        let title = &titles[place.index];
        let style = match (title.active, focused) {
            (true, true) => SELECTED,
            (true, false) => app.theme.style(Mark::TEXT.bold()),
            (false, _) => dim,
        };
        let shown = head(&text, place.width as usize);
        buf.set_string(place.x, bar.y, &shown, style);
    }
}

/// Документ в полях: текст или просмотр с полосой прокрутки. `live`: он в
/// фокусе, и в нём стоит курсор терминала. Без `paint` только подготовка.
fn draw_document(frame: &mut Frame, app: &mut App, body: Rect, live: bool, paint: bool) {
    app.settle_mode();
    app.set_origin(body.x);
    let digits = app.buffer.line_count().to_string().len() as u16;
    // Метки изменений стоят в пустой колонке за номером.
    let mut gutter = match app.view.settings.line_numbers {
        true => digits + 1,
        false => u16::from(app.changes.is_known()),
    };
    if body.width < gutter + MIN_TEXT_WIDTH {
        gutter = 0;
    }
    let area = TextArea {
        x: body.x + gutter,
        y: body.y,
        width: body.width - gutter,
        height: body.height,
    };
    app.prepare(area);
    // Последняя колонка просмотра: полоса прокрутки, перед ней пустая.
    let bar =
        (paint && app.mode == Mode::View && body.width > MARGIN + BAR_GAP + 1).then(|| Rect {
            x: body.x + body.width - 1,
            width: 1,
            ..body
        });
    app.set_bar(bar.map(|b| TextArea {
        x: b.x,
        y: b.y,
        width: b.width,
        height: b.height,
    }));
    if app.mode == Mode::View {
        app.prepare_preview(
            body.width.saturating_sub(MARGIN + BAR_GAP + 1) as usize,
            body.height as usize,
        );
    }

    if !paint {
        return;
    }
    if body.width > 0 && body.height > 0 {
        match app.mode {
            Mode::Edit => draw_text(frame, app, area, gutter, live),
            Mode::View => draw_preview(frame, app, body),
        }
    }
    if let Some(bar) = bar {
        draw_bar(frame, app, bar);
    }
}

/// Признак изменений стоит первым, а у длинного пути виден конец: имя файла.
fn header_text(app: &App, width: u16) -> String {
    let name = match &app.path {
        Some(p) => printable(&p.display().to_string()),
        None => app.lang.strings().untitled.into(),
    };
    let mark = if app.is_modified() { '*' } else { ' ' };
    let room = (width as usize).saturating_sub(2);
    format!("{mark}{}", tail(&name, room))
}

/// Конец строки, если целиком она не помещается.
fn tail(text: &str, room: usize) -> String {
    if text.width() <= room {
        return text.to_owned();
    }
    let mut tail = text;
    while tail.width() + 1 > room && !tail.is_empty() {
        let mut graphemes = tail.graphemes(true);
        graphemes.next();
        tail = graphemes.as_str();
    }
    format!("…{tail}")
}

/// Начало строки, если целиком она не помещается.
fn head(text: &str, room: usize) -> String {
    if text.width() <= room {
        return text.to_owned();
    }
    let mut head = text;
    while head.width() + 1 > room && !head.is_empty() {
        let last = head.graphemes(true).next_back().map_or(0, str::len);
        head = &head[..head.len() - last];
    }
    format!("{head}…")
}

fn draw_files(frame: &mut Frame, app: &App, area: Rect) {
    let Some(browser) = &app.browser else { return };
    if area.width < 2 || area.height == 0 {
        return;
    }
    let s = app.lang.strings();
    let focused = app.files_focused();
    let dim = app.theme.style(Mark::tone(Tone::Dim));
    let heading = app.theme.style(Mark::tone(Tone::Heading).bold());
    let border = area.x + area.width - 1;
    let room = area.width as usize - 1;
    let current = app.path.as_deref();
    let current = current.and_then(|p| std::path::absolute(p).ok());
    let buf = frame.buffer_mut();
    for y in area.y..area.y + area.height {
        buf.set_string(border, y, "│", dim);
    }
    let root = printable(&browser.tree.root().display().to_string());
    buf.set_string(area.x, area.y, tail(&root, room), heading);
    for (number, (row, selected)) in browser.tree.visible().enumerate() {
        let y = area.y + 1 + number as u16;
        if y >= area.y + area.height {
            break;
        }
        let indent = "  ".repeat(row.depth.min(room / 4));
        let (sign, name) = match row.kind {
            Kind::Up => ("", "..".to_owned()),
            Kind::Dir { open: true } => ("▾ ", printable(&row.name)),
            Kind::Dir { open: false } => ("▸ ", printable(&row.name)),
            Kind::File => ("  ", printable(&row.name)),
            Kind::Unreadable => ("  ", format!("({})", s.files_unreadable)),
            Kind::Cut => ("  ", format!("({})", s.files_cut)),
        };
        let mut style = match row.kind {
            Kind::Unreadable | Kind::Cut => dim,
            Kind::Dir { .. } | Kind::Up => app.theme.style(Mark::tone(Tone::Link)),
            Kind::File if Some(&row.path) == current.as_ref() => heading,
            Kind::File => app.theme.style(Mark::TEXT),
        };
        // Состояние git: цвет имени и буква у правого края.
        let git = app.git_status(row);
        let letter = git.map_or("", |g| g.letter());
        if let Some(g) = git {
            let tone = match g {
                GitStatus::Ignored => Tone::Dim,
                GitStatus::Untracked | GitStatus::Added => Tone::String,
                GitStatus::Staged => Tone::Type,
                GitStatus::Modified => Tone::Number,
                GitStatus::Conflict => Tone::Keyword,
            };
            style = style.patch(app.theme.style(Mark::tone(tone)));
        }
        if selected && focused {
            style = style.patch(SELECTED);
        }
        let badge = if letter.is_empty() || room < 8 { 0 } else { 2 };
        let text = head(&format!(" {indent}{sign}{name}"), room - badge);
        buf.set_string(area.x, y, &text, style);
        let end = area.x + text.width() as u16;
        for x in end..border {
            buf[(x, y)].set_style(style);
        }
        if badge > 0 {
            buf.set_string(border - 2, y, letter, style);
        }
    }
}

fn draw_settings(frame: &mut Frame, app: &App, selected: usize, area: Rect) {
    let s = app.lang.strings();
    // У параметра с клавишей она видна рядом.
    let title = |item: Setting| {
        let name = app.lang.setting(item);
        match item {
            Setting::LineNumbers => match first_key(app, Command::LineNumbers) {
                key if key.is_empty() => name.to_owned(),
                key => format!("{name} ({key})"),
            },
            _ => name.to_owned(),
        }
    };
    let name_width = |item: &Setting| title(*item).width();
    let names = Setting::ALL.iter().map(name_width).max().unwrap_or(0);
    const VALUE: usize = 16;
    let width = names + VALUE + 7;
    let rect = popup(area, width, Setting::ALL.len() + 1);
    let room = (rect.width as usize).saturating_sub(4);
    // На низком экране видна часть списка вокруг выбранного.
    let rows = rect.height.saturating_sub(3).max(1) as usize;
    let first = selected
        .saturating_sub(rows / 2)
        .min(Setting::ALL.len().saturating_sub(rows));
    let mut lines: Vec<Line> = Setting::ALL
        .iter()
        .enumerate()
        .skip(first)
        .take(rows)
        .map(|(index, item)| {
            let name = title(*item);
            let value = printable(&app.lang.setting_value(*item, &app.values));
            let value = head(&value, VALUE);
            let gap = " ".repeat(names.saturating_sub(name.width()) + 2);
            let style = if index == selected {
                SELECTED
            } else {
                Style::new()
            };
            Line::styled(format!(" {name}{gap}{value} "), style)
        })
        .collect();
    let path = app.config_path.as_ref();
    let path = path.map_or(String::new(), |p| printable(&p.display().to_string()));
    let dim = app.theme.style(Mark::tone(Tone::Dim));
    lines.push(Line::styled(format!(" {}", tail(&path, room)), dim));
    let block = Block::bordered()
        .title(format!(" {} ", s.settings_title))
        .title_bottom(format!(" {} ", s.settings_hint));
    frame.render_widget(Clear, rect);
    frame.render_widget(
        Paragraph::new(lines).style(app.theme.base()).block(block),
        rect,
    );
}

fn draw_text(frame: &mut Frame, app: &mut App, area: TextArea, gutter: u16, live: bool) {
    let theme = &app.theme;
    let view = &app.view;
    let tab = view.settings.tab_width;
    let selection = app.buffer.selection().unwrap_or(0..0);
    let cursor = app.buffer.cursor();

    // В обычном тексте скобки не структура.
    let coded = live && app.colors.is_active();
    let brackets = app.bracket_pair().filter(|_| coded);

    let mut y = area.y;
    let bottom = area.y + area.height;
    let right = area.x + area.width;
    let (mut line, mut first) = (view.top.line, view.top.row);
    while y < bottom && line < app.buffer.line_count() {
        let laid = view.lay_out(&app.buffer, line);
        let start = app.buffer.line_start(line);
        let marks = if app.colors.is_active() {
            app.colors.marks(line, laid.text.len())
        } else {
            mdline::marks(app.states.at(&app.buffer, line), &laid.text)
        };
        let hits: Vec<_> = match &app.search {
            Some(search) if laid.text.len() <= MATCH_MAX_LINE => {
                search.matches(&laid.text).collect()
            }
            _ => Vec::new(),
        };
        for (index, row) in laid.rows.iter().enumerate().skip(first) {
            if y >= bottom {
                break;
            }
            let buf = frame.buffer_mut();
            if index == 0 && gutter > 1 {
                let number = format!("{:>1$}", line + 1, gutter as usize - 1);
                buf.set_string(
                    area.x - gutter,
                    y,
                    number,
                    theme.style(Mark::tone(Tone::Dim)),
                );
            }
            if gutter > 0
                && let Some(sign) = app.changes.sign(line)
            {
                let (symbol, tone) = match sign {
                    Sign::Added => ("▎", Tone::String),
                    Sign::Modified => ("▎", Tone::Number),
                    Sign::Removed => ("▁", Tone::Keyword),
                };
                let last = index + 1 == laid.rows.len();
                if sign != Sign::Removed || last {
                    buf.set_string(area.x - 1, y, symbol, theme.style(Mark::tone(tone)));
                }
            }
            let mut end_column = 0;
            let mut cursor_x = None;
            let mut byte = row.byte_start;
            for g in layout::glyphs(&laid.text, *row, tab) {
                let pos = start + g.offset;
                if pos == cursor {
                    cursor_x = Some(g.column);
                }
                end_column = g.column + g.width;
                let mut style = theme.style(marks.get(byte).copied().unwrap_or_default());
                if hits.iter().any(|h| h.contains(&byte)) {
                    style = MATCH;
                }
                byte += g.text.len();
                if brackets.is_some_and(|(a, b)| pos == a || pos == b) {
                    style = style.patch(BRACKET);
                }
                if selection.contains(&pos) {
                    style = style.patch(SELECTED);
                }
                if g.column < view.left {
                    continue;
                }
                let x = area.x as usize + g.column - view.left;
                if x + g.width > right as usize {
                    continue;
                }
                buf[(x as u16, y)].set_symbol(g.symbol()).set_style(style);
                for extra in 1..g.width {
                    let cell = &mut buf[((x + extra) as u16, y)];
                    // Под широким символом ячейка пустая, под табуляцией пробел.
                    cell.set_symbol(" ").set_style(style);
                }
            }
            let last = index + 1 == laid.rows.len();
            let end = start + row.end;
            if last && cursor == end {
                cursor_x = Some(end_column);
            }
            // Выделенный перевод строки виден как одна ячейка.
            if last && selection.contains(&end) && end_column >= view.left {
                let x = area.x as usize + end_column - view.left;
                if x < right as usize {
                    buf[(x as u16, y)].set_style(SELECTED);
                }
            }
            if let Some(column) = cursor_x
                && live
                && app.dialog.is_none()
                && !app.help
                && !app.files_focused()
                && !app.console_focused()
                && column >= view.left
            {
                let x = (area.x as usize + column - view.left).min(right as usize - 1);
                frame.set_cursor_position(Position::new(x as u16, y));
            }
            y += 1;
        }
        line += 1;
        first = 0;
    }
}

fn draw_preview(frame: &mut Frame, app: &App, area: Rect) {
    let tab = app.view.settings.tab_width;
    let right = area.x + area.width;
    let buf = frame.buffer_mut();
    let mut put = |x: &mut u16, y: u16, text: &str, style: &dyn Fn(usize) -> Style| {
        let row = layout::rows(text, None, tab)[0];
        let mut byte = 0;
        for g in layout::glyphs(text, row, tab) {
            let style = style(byte);
            byte += g.text.len();
            if *x as usize + g.width > right as usize {
                *x = right;
                return;
            }
            buf[(*x, y)].set_symbol(g.symbol()).set_style(style);
            for extra in 1..g.width as u16 {
                buf[(*x + extra, y)].set_symbol(" ").set_style(style);
            }
            *x += g.width as u16;
        }
    };
    let selected = app.pane.selected_id();
    let on_screen = app.images_on_screen();
    for (row, line) in app.pane.visible().iter().enumerate() {
        let y = area.y + row as u16;
        let mut x = area.x + MARGIN;
        let mut offset = 0;
        let hits = app.pane.hits(row);
        let found = |style: Style, byte: usize| match hits.iter().find(|(h, _)| h.contains(&byte)) {
            Some((_, true)) => CURRENT_MATCH,
            Some((_, false)) => MATCH,
            None => style,
        };
        for span in &line.spans {
            let mut style = app.theme.style(span.mark);
            if span.item.is_some() && span.item == selected {
                style = style.patch(SELECTED);
            }
            put(&mut x, y, &span.text, &|byte| found(style, offset + byte));
            offset += span.text.len();
        }
        // Место картинки, которой ещё нет.
        if let Some(part) = line.image
            && part.row == 0
            && !on_screen.iter().any(|s| s.image == part.image)
        {
            let (alt, failed) = app.pane.image_note(part.image);
            let note = if failed { "✗" } else { "…" };
            let style = app.theme.style(Mark::tone(Tone::Dim));
            put(&mut x, y, &format!("▣ {alt} {note}"), &|_| style);
        }
        if let Some(text) = app.pane.code_text(line) {
            put(&mut x, y, text, &|byte| {
                found(
                    app.theme.style(app.pane.code_mark(line, byte)),
                    offset + byte,
                )
            });
        }
    }
    // Выделенное мышью, поверх текста.
    for row in 0..area.height as usize {
        let Some(columns) = app.pane.picked_columns(row) else {
            continue;
        };
        let y = area.y + row as u16;
        let from = (area.x + MARGIN).saturating_add(columns.start.min(u16::MAX as usize) as u16);
        let to = (area.x + MARGIN).saturating_add(columns.end.min(u16::MAX as usize) as u16);
        for x in from..to.min(right) {
            let cell = &mut buf[(x, y)];
            cell.set_style(cell.style().patch(SELECTED));
        }
    }
    for place in on_screen {
        if let Some(picture) = app.pane.picture(place.image) {
            let x = place.x.min(area.width);
            let target = Rect {
                x: area.x + x,
                width: area.width - x,
                ..area
            };
            let position = SignedPosition { x: 0, y: place.y };
            SlicedImage::new(picture, position).render(target, buf);
        }
    }
}

fn area(rect: Rect) -> TextArea {
    TextArea {
        x: rect.x,
        y: rect.y,
        width: rect.width,
        height: rect.height,
    }
}

/// Отрезает консоль от рабочей области: нижнюю снизу, правую справа. Каждой
/// стороне хотя бы строка или колонка, плюс граница.
fn split_console(app: &App, place: Place, body: Rect) -> (Rect, Option<Split>) {
    let share = u32::from(app.console_share(place));
    match place {
        Place::Bottom => {
            if !app.has(place) || body.height < 3 {
                return (body, None);
            }
            let wanted = (u32::from(body.height) * share / 100) as u16;
            let console = wanted.clamp(1, body.height - 2);
            let document = body.height - console - 1;
            let divider = TextArea {
                y: body.y + document,
                height: 1,
                ..area(body)
            };
            let split = Split {
                whole: area(body),
                divider,
                title: divider,
                console: TextArea {
                    y: body.y + document + 1,
                    height: console,
                    ..area(body)
                },
            };
            let top = Rect {
                height: document,
                ..body
            };
            (top, Some(split))
        }
        Place::Side => {
            // Справа строка названия, под ней консоль.
            if !app.has(place) || body.width < 3 || body.height < 2 {
                return (body, None);
            }
            let wanted = (u32::from(body.width) * share / 100) as u16;
            let console = wanted.clamp(1, body.width - 2);
            let document = body.width - console - 1;
            let x = body.x + document + 1;
            let split = Split {
                whole: area(body),
                divider: TextArea {
                    x: body.x + document,
                    width: 1,
                    ..area(body)
                },
                title: TextArea {
                    x,
                    width: console,
                    height: 1,
                    ..area(body)
                },
                console: TextArea {
                    x,
                    y: body.y + 1,
                    width: console,
                    height: body.height - 1,
                },
            };
            let left = Rect {
                width: document,
                ..body
            };
            (left, Some(split))
        }
    }
}

/// Цвет консоли. Цвет по умолчанию берётся у темы, а не у терминала: иначе у
/// темы со своим фоном консоль была бы другого цвета.
fn console_color(color: vt100::Color) -> Option<Color> {
    match color {
        vt100::Color::Default => None,
        vt100::Color::Idx(n) => Some(Color::Indexed(n)),
        vt100::Color::Rgb(r, g, b) => Some(Color::Rgb(r, g, b)),
    }
}

fn draw_console(frame: &mut Frame, app: &App, place: Place, split: Split) {
    let Some(console) = app.console(place) else {
        return;
    };
    let s = app.lang.strings();
    let focused = app.console_focus() == Some(place);
    // Граница и название оболочки; границу можно тянуть мышью.
    let hint = match (place, focused) {
        (Place::Bottom, true) => s.console_back,
        (Place::Bottom, false) => s.console_to,
        (Place::Side, true) => s.side_back,
        (Place::Side, false) => s.side_to,
    };
    // Правая консоль и так видна по месту: только оболочка и подсказка.
    let shell = printable(&console.title);
    let title = match place {
        Place::Bottom => format!(" {}: {shell} | {hint} ", app.lang.command(place.command())),
        Place::Side => format!(" {shell} | {hint} "),
    };
    let style = match focused {
        true => BAR,
        false => app.theme.style(Mark::tone(Tone::Dim)),
    };
    let buf = frame.buffer_mut();
    let (d, line) = (split.divider, split.title);
    let symbol = match place {
        Place::Bottom => "─",
        Place::Side => "│",
    };
    for y in d.y..d.y + d.height {
        for x in d.x..d.x + d.width {
            buf[(x, y)].set_symbol(symbol).set_style(style);
        }
    }
    if place == Place::Side {
        buf.set_style(rect(line), style);
    }
    let room = line.width.saturating_sub(2) as usize;
    buf.set_string(line.x + 1, line.y, head(&title, room), style);

    let area = split.console;
    let parser = console.screen();
    let screen = parser.screen();
    let base = app.theme.base();
    for row in 0..area.height {
        let mut col = 0;
        while col < area.width {
            let (x, y) = (area.x + col, area.y + row);
            let Some(cell) = screen.cell(row, col) else {
                buf[(x, y)].set_symbol(" ").set_style(base);
                col += 1;
                continue;
            };
            let mut style = base;
            if let Some(color) = console_color(cell.fgcolor()) {
                style = style.fg(color);
            }
            if let Some(color) = console_color(cell.bgcolor()) {
                style = style.bg(color);
            }
            for (on, modifier) in [
                (cell.bold(), Modifier::BOLD),
                (cell.italic(), Modifier::ITALIC),
                (cell.underline(), Modifier::UNDERLINED),
                (cell.inverse(), Modifier::REVERSED),
                (cell.dim(), Modifier::DIM),
            ] {
                if on {
                    style = style.add_modifier(modifier);
                }
            }
            let text = match cell.contents() {
                "" => " ".to_owned(),
                text => printable(&hyperlink::clean(text)),
            };
            if console
                .picked_columns(row)
                .is_some_and(|c| c.contains(&col))
            {
                style = style.patch(SELECTED);
            }
            let wide = cell.is_wide() && col + 1 < area.width;
            buf[(x, y)].set_symbol(&text).set_style(style);
            if wide {
                buf[(x + 1, y)].set_symbol(" ").set_style(style);
            }
            col += if wide { 2 } else { 1 };
        }
    }
    let (row, col) = screen.cursor_position();
    let cursor_shown = focused && !screen.hide_cursor() && screen.scrollback() == 0;
    if cursor_shown && row < area.height && col < area.width && app.dialog.is_none() && !app.help {
        frame.set_cursor_position(Position::new(area.x + col, area.y + row));
    }
}

/// Где ползунок на полосе высотой `track`: начало и длина. `None`: всё видно.
fn thumb(top: usize, height: usize, total: usize, track: usize) -> Option<(usize, usize)> {
    if total <= height || track == 0 {
        return None;
    }
    let length = (track * height / total).clamp(1, track);
    let room = track - length;
    let lowest = total - height;
    // Сдвиг на одну строку уже заметен, а в конце ползунок точно внизу.
    let start = match top.min(lowest) {
        0 => 0,
        top if top == lowest => room,
        top if room < 2 => room * top / lowest,
        top => (room * top / lowest).clamp(1, room - 1),
    };
    Some((start, length))
}

fn draw_bar(frame: &mut Frame, app: &App, area: Rect) {
    if !app.pane.is_ready() {
        return;
    }
    let (top, height, total) = app.pane.position();
    let Some((start, length)) = thumb(top, height, total, area.height as usize) else {
        return;
    };
    let track = app.theme.style(Mark::tone(Tone::Dim));
    let handle = app.theme.style(Mark::tone(Tone::Heading));
    let buf = frame.buffer_mut();
    for row in 0..area.height as usize {
        let (symbol, style) = match (start..start + length).contains(&row) {
            true => ("┃", handle),
            false => ("│", track),
        };
        buf[(area.x, area.y + row as u16)]
            .set_symbol(symbol)
            .set_style(style);
    }
}

fn footer_text(app: &App) -> String {
    let mode = app.lang.mode(app.mode);
    if let Some(message) = &app.message {
        return format!(" {mode} | {}", printable(message));
    }
    let s = app.lang.strings();
    match app.console_focus() {
        Some(Place::Bottom) => return format!(" {}", s.console_hint),
        Some(Place::Side) => return format!(" {}", s.side_hint),
        None => {}
    }
    if app.files_focused() {
        return format!(" {}", s.files_hint);
    }
    if app.mode == Mode::View && !app.pane.is_ready() {
        return format!(" {mode} | {}", app.preview_note());
    }
    if app.mode == Mode::View {
        match app.pane.selected_item() {
            Some(Item::Link(url)) => {
                return format!(" {mode} | Enter: {}", printable(url));
            }
            Some(Item::Task { .. }) => {
                let key = app.keymap.chords(Command::ToggleCheckbox).join("/");
                let name = app.lang.command(Command::ToggleCheckbox);
                return format!(" {mode} | {key}: {name}");
            }
            None => {}
        }
    }
    let place = match app.mode {
        Mode::Edit => {
            let (line, column) = app.cursor_line_column();
            format!("{line}:{column}")
        }
        Mode::View => {
            let pos = app.buffer.pos_of_byte(app.pane.source_at_top());
            let line = app.buffer.line_of(pos) + 1;
            match app.pane.percent() {
                Some(percent) => format!("{line}/{} {percent}%", app.buffer.line_count()),
                None => format!("{line}/{}", app.buffer.line_count()),
            }
        }
    };
    let eol = match (app.buffer.ends.mixed, app.buffer.ends.eol) {
        (true, _) => "LF+CRLF",
        (_, Eol::Lf) => "LF",
        (_, Eol::Crlf) => "CRLF",
    };
    // Сначала главное: на узком экране конец не виден.
    let mut text = format!(" {mode} | {place} | {} | {eol}", app.format);
    let indent = app.indent();
    let usual = !indent.tabs && indent.width == app.view.settings.tab_width;
    if app.mode == Mode::Edit && !usual {
        let size = match indent.tabs {
            true => "Tab".to_owned(),
            false => indent.width.to_string(),
        };
        text += &format!(" | {} {size}", s.indent);
    }
    let toggled = app.lang.mode(app.mode.toggled()).to_lowercase();
    // У исходного кода просмотра нет, подсказывать нечего.
    let toggle = match app.mode == Mode::View || app.has_preview() {
        true => first_key(app, Command::ToggleMode),
        false => String::new(),
    };
    let command = |c| app.lang.command(c).to_lowercase();
    for (keys, name) in [
        (toggle, toggled),
        (first_key(app, Command::Help), s.help.to_owned()),
        (
            app.keymap.chords(Command::Quit).join("/"),
            s.quit.to_owned(),
        ),
        (
            first_key(app, Command::Settings),
            command(Command::Settings),
        ),
        (first_key(app, Command::Files), command(Command::Files)),
    ] {
        if !keys.is_empty() {
            text += &format!(" | {keys}: {name}");
        }
    }
    text
}

fn first_key(app: &App, command: Command) -> String {
    app.keymap
        .chords(command)
        .into_iter()
        .next()
        .unwrap_or_default()
}

fn draw_field(frame: &mut Frame, field: &Field, area: Rect) {
    let label = format!(" {}: ", field.title);
    let before = label.width() + field.text[..field.cursor].width();
    // Длинный текст сдвигается, чтобы курсор оставался виден.
    let shift = (before + 1).saturating_sub(area.width as usize);
    let text = format!("{label}{}", field.text);
    let line = Paragraph::new(text).style(BAR).scroll((0, shift as u16));
    frame.render_widget(line, area);
    if area.width > 0 && area.height > 0 {
        let x = area.x + (before - shift).min(area.width as usize - 1) as u16;
        frame.set_cursor_position(Position::new(x, area.y));
    }
}

fn popup(area: Rect, width: usize, rows: usize) -> Rect {
    let width = (width.min(u16::MAX as usize) as u16).min(area.width);
    let height = (rows.min(u16::MAX as usize - 2) as u16 + 2).min(area.height);
    Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    }
}

/// Возвращает, где на экране пункты и номер первого из них.
fn draw_menu(frame: &mut Frame, menu: &Menu, area: Rect, base: Style) -> (TextArea, usize) {
    let title = format!(" {} ", printable(&menu.title));
    let widest = menu.items.iter().map(|(name, _)| name.width()).max();
    let width = widest.unwrap_or(0).max(title.width()) + 4;
    let mut rect = popup(area, width, menu.items.len());
    if let Some((x, y)) = menu.at {
        rect.x = x.clamp(area.x, area.x + area.width - rect.width);
        rect.y = y.clamp(area.y, area.y + area.height - rect.height);
    }
    // В оглавлении большого файла тысячи строк, рисуются только видимые.
    let rows = rect.height.saturating_sub(2) as usize;
    let first = menu
        .selected
        .saturating_sub(rows / 2)
        .min(menu.items.len().saturating_sub(rows));
    let lines: Vec<Line> = menu
        .items
        .iter()
        .enumerate()
        .skip(first)
        .take(rows)
        .map(|(index, (name, _))| {
            let style = if index == menu.selected {
                SELECTED
            } else {
                Style::new()
            };
            Line::styled(format!(" {} ", printable(name)), style)
        })
        .collect();
    let list = Paragraph::new(lines)
        .style(base)
        .block(Block::bordered().title(title));
    frame.render_widget(Clear, rect);
    frame.render_widget(list, rect);
    let inner = TextArea {
        x: rect.x + 1,
        y: rect.y + 1,
        width: rect.width.saturating_sub(2),
        height: rows as u16,
    };
    (inner, first)
}

/// Окно выбора. Возвращает, где на экране пункты и номер первого из них.
fn draw_picker(frame: &mut Frame, app: &App, picker: &Picker, area: Rect) -> (TextArea, usize) {
    let s = app.lang.strings();
    let rect = popup(area, PICKER_WIDTH, PICKER_ROWS + 1);
    let room = rect.width.saturating_sub(4) as usize;
    let title = format!(" {} ", head(&printable(&picker.title), room));
    let (shown, all) = (picker.shown.len(), picker.items.len());
    let mut count = format!("{shown} {} {all}", s.of);
    if picker.cut {
        count += &format!(", {}", s.files_cut);
    }
    if picker.loading {
        count += &format!(", {}", s.searching);
    }
    let block = Block::bordered()
        .title(title)
        .title_bottom(format!(" {count} "));
    let inner = block.inner(rect);
    frame.render_widget(Clear, rect);
    frame.render_widget(block.style(app.theme.base()), rect);
    let rows = inner.height.saturating_sub(1) as usize;
    let list = TextArea {
        x: inner.x,
        y: inner.y + 1,
        width: inner.width,
        height: rows as u16,
    };
    if inner.width < 4 || inner.height == 0 {
        return (TextArea::default(), 0);
    }

    // Строка ввода; длинный текст сдвигается, чтобы был виден курсор.
    let width = inner.width as usize;
    let before = 2 + picker.text[..picker.cursor].width();
    let shift = (before + 1).saturating_sub(width);
    let input = Rect { height: 1, ..inner };
    let line = Paragraph::new(format!("> {}", picker.text)).style(app.theme.base());
    frame.render_widget(line.scroll((0, shift as u16)), input);
    let x = inner.x + (before - shift).min(width - 1) as u16;
    frame.set_cursor_position(Position::new(x, inner.y));

    let first = picker
        .selected
        .saturating_sub(rows / 2)
        .min(shown.saturating_sub(rows));
    let plain = app.theme.style(Mark::TEXT);
    let dim = app.theme.style(Mark::tone(Tone::Dim));
    let found = app.theme.style(Mark::tone(Tone::Heading).bold());
    let buf = frame.buffer_mut();
    for (number, row) in picker.shown.iter().skip(first).take(rows).enumerate() {
        let y = list.y + number as u16;
        let item = &picker.items[row.item];
        let chosen = |style: Style| match first + number == picker.selected {
            true => style.patch(SELECTED),
            false => style,
        };
        for x in inner.x..inner.x + inner.width {
            buf[(x, y)].set_symbol(" ").set_style(chosen(plain));
        }
        let note = match item.note.width() {
            0 => 0,
            n => n + 1,
        };
        let end = inner.x as usize + width.saturating_sub(note + 1);
        let mut x = inner.x as usize + 1;
        for (index, c) in item.text.chars().enumerate() {
            let mut bytes = [0; 4];
            let c = &*c.encode_utf8(&mut bytes);
            if x + c.width() > end {
                break;
            }
            let style = match row.marked.binary_search(&index) {
                Ok(_) => found,
                Err(_) => plain,
            };
            buf.set_string(x as u16, y, c, chosen(style));
            x += c.width();
        }
        if note > 0 && width > note + 2 {
            let x = inner.x + (width - note) as u16;
            buf.set_string(x, y, &item.note, chosen(dim));
        }
    }
    (list, first)
}

/// Возвращает, сколько строк не поместилось.
fn draw_help(frame: &mut Frame, app: &App, area: Rect) -> usize {
    const COLUMN: usize = 38;
    const KEYS: usize = 14;
    let rows: Vec<String> = Command::ALL
        .iter()
        .map(|c| {
            // Сочетания, которые помещаются; первое всегда.
            let mut keys = String::new();
            for chord in app.keymap.chords(*c) {
                if keys.is_empty() {
                    keys = chord;
                } else if keys.width() + 2 + chord.width() <= KEYS {
                    keys = format!("{keys}, {chord}");
                }
            }
            format!(" {keys:<KEYS$} {}", app.lang.command(*c))
        })
        .collect();
    // Не помещается по высоте: вторая колонка, если хватает ширины.
    let high = rows.len() + 2 <= area.height as usize;
    let wide = area.width as usize >= 2 * COLUMN + 2;
    let (columns, count) = match high || !wide {
        true => (1, rows.len()),
        false => (2, rows.len().div_ceil(2)),
    };
    let rows: Vec<Line> = (0..count)
        .map(|y| {
            let mut line = rows[y].clone();
            if let Some(second) = rows.get(y + count) {
                let gap = COLUMN.saturating_sub(line.width());
                line = format!("{line}{}{second}", " ".repeat(gap));
            }
            Line::from(line)
        })
        .collect();
    let rect = popup(area, columns * COLUMN + 2, rows.len());
    let hidden = (rows.len() + 2).saturating_sub(rect.height as usize);
    let mut block = Block::bordered().title(app.lang.strings().help_title);
    if hidden > 0 {
        block = block.title_bottom(" ↑↓ ");
    }
    let top = app.help_top.min(hidden) as u16;
    let text = Paragraph::new(rows).style(app.theme.base()).block(block);
    frame.render_widget(Clear, rect);
    frame.render_widget(text.scroll((top, 0)), rect);
    hidden
}

/// Строка для вывода вне области текста: без управляющих символов.
pub fn printable(text: &str) -> String {
    let row = layout::rows(text, None, 4)[0];
    layout::glyphs(text, row, 4)
        .map(|g| if g.text == "\t" { " " } else { g.symbol() }.to_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Options;
    use crate::buffer::Buffer;
    use crate::clipboard::Local;
    use crate::i18n::Lang;
    use crate::input::Input;
    use ratatui::Terminal;
    use ratatui::backend::{Backend, TestBackend};

    fn app(text: &str) -> App {
        let options = Options {
            path: None,
            dir: None,
            mode: Mode::Edit,
            lang: Lang::Ru,
            encoding: None,
            line: None,
            config: crate::config::Config::default(),
            config_path: None,
            warnings: Vec::new(),
            state_dir: None,
        };
        let opener = Box::new(crate::links::System);
        let mut app = App::open(options, Box::<Local>::default(), opener).unwrap();
        app.buffer = Buffer::new(text);
        app
    }

    fn terminal(app: &mut App, width: u16, height: u16) -> Terminal<TestBackend> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|f| draw(f, app)).unwrap();
        terminal
    }

    fn screen(app: &mut App, width: u16, height: u16) -> Vec<String> {
        let terminal = terminal(app, width, height);
        let buffer = terminal.backend().buffer();
        (0..height)
            .map(|y| (0..width).map(|x| buffer[(x, y)].symbol()).collect())
            .collect()
    }

    fn press(app: &mut App, key: &str) {
        app.handle(Input::Key(key.parse().unwrap()));
    }

    #[test]
    fn shows_mode_text_and_hints() {
        let mut app = app("# Привет\nмир\n");
        let rows = screen(&mut app, 100, 6);
        assert!(rows[0].starts_with(" без имени "));
        assert!(rows[1].starts_with("1 # Привет"));
        assert!(rows[5].contains("ПРАВКА | 1:1 | UTF-8 | LF"));
        assert!(rows[5].contains("F5: просмотр"));
        assert!(rows[5].contains("F9: настройки"));
        press(&mut app, "f5");
        assert!(screen(&mut app, 100, 6)[5].contains("ПРОСМОТР"));
    }

    #[test]
    fn marks_unsaved_text() {
        let mut app = app("");
        press(&mut app, "enter");
        assert!(screen(&mut app, 40, 4)[0].starts_with("*без имени "));
    }

    #[test]
    fn long_path_keeps_the_mark_and_the_file_name() {
        let mut app = app("");
        app.path = Some("каталог/".repeat(20).into());
        app.path.as_mut().unwrap().push("заметка.md");
        press(&mut app, "enter");
        let row = &screen(&mut app, 40, 4)[0];
        assert!(
            row.starts_with("*…") && row.trim_end().ends_with("/заметка.md"),
            "{row}"
        );
    }

    #[test]
    fn wraps_long_lines_and_places_the_cursor() {
        let mut app = app("один два три четыре пять шесть");
        press(&mut app, "ctrl+end");
        let mut t = terminal(&mut app, 24, 6);
        let buffer = t.backend().buffer();
        let row = |y| (0..24).map(|x| buffer[(x, y)].symbol()).collect::<String>();
        assert!(row(1).starts_with("1 один два три четыре "));
        assert!(row(2).starts_with("  пять шесть"));
        assert_eq!(
            t.backend_mut().get_cursor_position().unwrap(),
            Position::new(12, 2)
        );
    }

    #[test]
    fn selection_is_highlighted() {
        let mut app = app("ab\ncd");
        terminal(&mut app, 30, 4);
        press(&mut app, "shift+down");
        let t = terminal(&mut app, 30, 4);
        let on = |x, y| {
            t.backend().buffer()[(x, y)]
                .modifier
                .contains(Modifier::REVERSED)
        };
        assert!(on(2, 1) && on(3, 1) && on(4, 1), "text and line break");
        assert!(!on(5, 1) && !on(2, 2));
    }

    #[test]
    fn preview_shows_rendered_markdown() {
        let mut app = app("# Привет\n\n- [x] **дело**\n\n```rust\nlet x = 1;\n```\n");
        press(&mut app, "f5");
        let t = terminal(&mut app, 40, 12);
        let buffer = t.backend().buffer();
        let row = |y: u16| (0..40).map(|x| buffer[(x, y)].symbol()).collect::<String>();
        assert!(row(1).starts_with(" Привет"));
        assert!(row(4).starts_with(" ☑ дело"));
        assert!(buffer[(3, 4)].modifier.contains(Modifier::BOLD));
        assert!(row(7).starts_with(" │ let x = 1;"));
        assert_eq!(buffer[(3, 7)].fg, Color::Magenta);
        assert_eq!(buffer[(11, 7)].fg, Color::Yellow);
    }

    #[test]
    fn editor_highlights_markup() {
        let mut app = app("# Глава\nтекст `код`\n");
        let t = terminal(&mut app, 40, 5);
        let buffer = t.backend().buffer();
        assert_eq!(buffer[(2, 1)].fg, Color::Cyan);
        assert_eq!(buffer[(2, 2)].fg, Color::Reset);
        assert_eq!(buffer[(9, 2)].fg, Color::Green);
    }

    #[test]
    fn source_files_are_highlighted_by_language() {
        let text = "#!/usr/bin/env python3\n# заметка\ndef f():\n    return 'да'\n";
        for name in ["x.py", "скрипт"] {
            let mut app = app(text);
            app.path = Some(name.into());
            app.pane.reset(app.path.clone());
            let color = |app: &mut App, word: &str| {
                let mut t = terminal(app, 40, 8);
                // Пока подсветка не успела, программа перерисовывает сама.
                for _ in 0..1000 {
                    if !app.is_busy() {
                        break;
                    }
                    t.draw(|f| draw(f, app)).unwrap();
                }
                assert!(!app.is_busy());
                let buffer = t.backend().buffer();
                for y in 0..8 {
                    let row: Vec<&str> = (0..40).map(|x| buffer[(x, y)].symbol()).collect();
                    let line = row.concat();
                    if let Some(at) = line.find(word) {
                        let x = line[..at].chars().count() as u16;
                        return buffer[(x, y)].fg;
                    }
                }
                panic!("{word} is not on the screen");
            };
            // Комментарий Python, а не заголовок Markdown.
            assert_eq!(color(&mut app, "заметка"), Color::DarkGray, "{name}");
            assert_eq!(color(&mut app, "def"), Color::Magenta, "{name}");
            assert_eq!(color(&mut app, "да"), Color::Green, "{name}");
            // Просмотра у исходного кода нет, и подсказки о нём тоже.
            assert!(!screen(&mut app, 100, 8)[7].contains("F5"), "{name}");
            press(&mut app, "f5");
            assert_eq!(app.mode, Mode::Edit, "{name}");
        }
        // Сценарии Windows и файлы сборки: комментарий в начале каждого.
        for (name, text) in [
            ("build.cmd", "REM заметка\n"),
            ("run.ps1", "# заметка\n"),
            ("app.pro", "# заметка\n"),
            ("CMakeLists.txt", "# заметка\n"),
        ] {
            let mut app = app(text);
            app.path = Some(name.into());
            app.pane.reset(app.path.clone());
            let mut t = terminal(&mut app, 40, 5);
            for _ in 0..1000 {
                if !app.is_busy() {
                    break;
                }
                t.draw(|f| draw(f, &mut app)).unwrap();
            }
            let buffer = t.backend().buffer();
            let row: String = (0..40).map(|x| buffer[(x, 1)].symbol()).collect();
            let x = row[..row.find("заметка").unwrap()].chars().count() as u16;
            assert_eq!(buffer[(x, 1)].fg, Color::DarkGray, "{name}");
        }
        // Markdown и обычный текст подсвечиваются по-прежнему.
        let mut app = app("# Глава\n");
        app.path = Some("a.txt".into());
        let t = terminal(&mut app, 40, 5);
        assert_eq!(t.backend().buffer()[(2, 1)].fg, Color::Cyan);
    }

    #[test]
    fn survives_any_window_size() {
        let mut app = app("текст 日本語 e\u{301}\tконец\n\n");
        for (w, h) in (1..30).flat_map(|w| (1..6).map(move |h| (w, h))) {
            for setup in 0..4 {
                app.help = setup == 1;
                app.dialog = None;
                if setup == 2 {
                    press(&mut app, "f8");
                } else if setup == 3 {
                    press(&mut app, "f12");
                }
                screen(&mut app, w, h);
            }
            app.dialog = None;
            app.help = false;
            press(&mut app, "ctrl+end");
            screen(&mut app, w, h);
            press(&mut app, "f5");
            screen(&mut app, w, h);
            press(&mut app, "f5");
            press(&mut app, "ctrl+home");
        }
    }

    #[test]
    fn menu_and_field_are_shown() {
        let mut app = app("x");
        press(&mut app, "f8");
        let rows = screen(&mut app, 60, 24).join("\n");
        assert!(rows.contains("CP1251") && rows.contains("CRLF"), "{rows}");
        press(&mut app, "esc");
        press(&mut app, "f12");
        assert!(screen(&mut app, 60, 6)[5].contains("Имя файла"));
    }

    #[test]
    fn control_characters_never_reach_the_terminal() {
        assert_eq!(printable("a\x1b[31m\u{202e}\tb"), "a\u{fffd}[31m\u{fffd} b");
        let mut app = app("a\x1b[31mb");
        assert!(screen(&mut app, 40, 4).iter().all(|r| !r.contains('\x1b')));
    }

    #[test]
    fn console_default_colors_come_from_the_theme() {
        assert_eq!(console_color(vt100::Color::Default), None);
        assert_eq!(console_color(vt100::Color::Idx(3)), Some(Color::Indexed(3)));
        assert_eq!(
            console_color(vt100::Color::Rgb(1, 2, 3)),
            Some(Color::Rgb(1, 2, 3))
        );
    }

    #[test]
    fn thumb_shows_where_the_screen_is() {
        assert_eq!(thumb(0, 10, 10, 10), None);
        assert_eq!(thumb(0, 10, 5, 10), None);
        assert_eq!(thumb(0, 10, 100, 10), Some((0, 1)));
        assert_eq!(thumb(90, 10, 100, 10), Some((9, 1)));
        assert_eq!(thumb(1, 10, 100, 10), Some((1, 1)), "a move shows at once");
        assert_eq!(
            thumb(89, 10, 100, 10),
            Some((8, 1)),
            "only the end is at the end"
        );
        assert_eq!(thumb(45, 10, 100, 10), Some((4, 1)));
        assert_eq!(thumb(5, 10, 20, 10), Some((2, 5)));
        assert_eq!(thumb(0, 10, 11, 10), Some((0, 9)));
        assert_eq!(thumb(1, 10, 11, 10), Some((1, 9)));
        assert_eq!(thumb(0, 3, 1_000_000, 3), Some((0, 1)));
        assert_eq!(thumb(500, 3, 1_000_000, 3), Some((1, 1)));
        assert_eq!(thumb(5, 1, 10, 1), Some((0, 1)));
        assert_eq!(thumb(0, 0, 10, 0), None);
    }

    #[test]
    fn preview_shows_the_scroll_position() {
        let text: String = (0..100).map(|i| format!("абзац {i}\n\n")).collect();
        let mut app = app(&text);
        press(&mut app, "f5");
        let rows = screen(&mut app, 60, 12);
        let bar: String = rows[1..11]
            .iter()
            .map(|r| r.chars().last().unwrap())
            .collect();
        assert_eq!(bar, "┃│││││││││");
        assert!(rows[11].contains("1/201 0%"), "{}", rows[11]);
        press(&mut app, "pagedown");
        let rows = screen(&mut app, 60, 12);
        let bar: String = rows[1..11]
            .iter()
            .map(|r| r.chars().last().unwrap())
            .collect();
        assert_eq!(bar, "│┃││││││││");
        assert!(rows[11].contains("/201 5%"), "{}", rows[11]);
        press(&mut app, "end");
        let rows = screen(&mut app, 60, 12);
        assert!(rows[10].ends_with('┃') && rows[11].contains(" 100%"));
        // Текст до полосы не доходит.
        // Слово без пробелов заполняет строку до конца.
        let long = format!("{}\n", "ж".repeat(200));
        let mut app = self::app(&long);
        press(&mut app, "f5");
        let rows = screen(&mut app, 30, 6);
        // Текст отделён от полосы пустой колонкой.
        let gap = |r: &String| r.chars().rev().nth(1);
        assert!(rows[1..5].iter().all(|r| gap(r) == Some(' ')), "{rows:?}");
        let mut app = self::app("коротко\n");
        press(&mut app, "f5");
        let rows = screen(&mut app, 30, 6);
        assert!(
            !rows[5].contains('%') && !rows.join("").contains('┃'),
            "all is visible"
        );
        // В правке полосы нет.
        press(&mut app, "f5");
        let rows = screen(&mut app, 30, 6);
        assert!(!rows.join("").contains('┃'));
        for (width, height) in [(1, 3), (2, 3), (3, 3), (5, 1)] {
            press(&mut app, "f5");
            screen(&mut app, width, height);
            press(&mut app, "f5");
        }
    }

    #[test]
    fn panel_shows_files_beside_the_text() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("каталог")).unwrap();
        std::fs::write(dir.path().join("файл с очень длинным именем.md"), "").unwrap();
        std::fs::write(dir.path().join("\u{1b}[31m.md"), "").unwrap_or(());
        let mut app = app("# Привет\n");
        app.config_path = None;
        press(&mut app, "f4");
        app.browser.as_mut().unwrap().tree = crate::files::Tree::new(dir.path(), false);
        let rows = screen(&mut app, 100, 12);
        let shown = rows.join("\n");
        assert!(rows[2].starts_with(" .."), "{shown}");
        assert!(rows[3].starts_with(" ▸ каталог"), "{shown}");
        assert!(shown.contains("файл с очень длинным") && shown.contains('…'));
        assert!(!shown.contains('\u{1b}'));
        assert!(
            rows[1]
                .chars()
                .skip(29)
                .collect::<String>()
                .starts_with("│1 # Привет")
        );
        assert!(rows[11].contains("ФАЙЛЫ"));
        // Узкий экран: панель вместо текста, без неё текст целиком.
        let rows = screen(&mut app, 40, 12);
        assert!(!rows.join("").contains("Привет"));
        press(&mut app, "esc");
        let rows = screen(&mut app, 40, 12);
        assert!(rows[1].starts_with("1 # Привет"));
        for (width, height) in [(1, 1), (2, 2), (3, 5), (17, 3), (60, 2)] {
            screen(&mut app, width, height);
            press(&mut app, "f4");
            screen(&mut app, width, height);
            press(&mut app, "esc");
        }
    }

    /// Буквы и цвета git у правого края панели, если git установлен.
    #[test]
    fn panel_shows_git_status() {
        let git = |dir: &std::path::Path, args: &[&str]| {
            std::process::Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(args)
                .output()
                .is_ok_and(|o| o.status.success())
        };
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        if !git(root, &["init", "-q"]) {
            return;
        }
        git(root, &["config", "user.email", "test@example.com"]);
        git(root, &["config", "user.name", "test"]);
        std::fs::create_dir(root.join("каталог")).unwrap();
        std::fs::write(root.join("каталог/a.md"), "a").unwrap();
        std::fs::write(root.join("b.md"), "b").unwrap();
        git(root, &["add", "-A"]);
        git(root, &["commit", "-qm", "first"]);
        std::fs::write(root.join("каталог/a.md"), "изменено").unwrap();
        std::fs::write(root.join("b.md"), "в индексе").unwrap();
        git(root, &["add", "b.md"]);
        std::fs::write(root.join("новый.md"), "").unwrap();

        let mut app = app("# Привет\n");
        app.config_path = None;
        press(&mut app, "f4");
        app.browser.as_mut().unwrap().tree = crate::files::Tree::new(root, false);
        let start = std::time::Instant::now();
        loop {
            app.tick(std::time::Instant::now());
            let b = app.browser.as_ref().unwrap();
            if b.tree
                .visible()
                .any(|(row, _)| app.git_status(row).is_some())
            {
                break;
            }
            assert!(start.elapsed().as_secs() < 20, "no git status");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let mut t = terminal(&mut app, 100, 12);
        t.draw(|f| draw(f, &mut app)).unwrap();
        let buffer = t.backend().buffer();
        let row_of = |name: &str| {
            (0..12)
                .map(|y| {
                    (
                        y,
                        (0..30).map(|x| buffer[(x, y)].symbol()).collect::<String>(),
                    )
                })
                .find(|(_, row)| row.contains(name))
                .unwrap_or_else(|| panic!("{name}"))
        };
        for (name, letter, color) in [
            ("каталог", "M", Color::Yellow),
            ("b.md", "S", Color::Cyan),
            ("новый.md", "U", Color::Green),
        ] {
            let (y, row) = row_of(name);
            assert_eq!(
                row.trim_end()
                    .trim_end_matches('│')
                    .trim_end()
                    .chars()
                    .last(),
                letter.chars().next(),
                "{row}"
            );
            assert_eq!(buffer[(27, y)].symbol(), letter, "{row}");
            assert_eq!(buffer[(27, y)].fg, color, "{name}");
        }
        // Выключено в настройках: ни букв, ни цвета.
        app.values.files_git = false;
        app.browser.as_mut().unwrap().git.clear();
        let rows = screen(&mut app, 100, 12);
        // Строки файлов, без пути к каталогу: его случайное имя может
        // кончаться на M.
        let names = ["каталог", "b.md", "новый.md"];
        let panels: Vec<_> = rows
            .iter()
            .filter(|r| r.contains('│'))
            .map(|r| r.split('│').next().unwrap().trim_end())
            .filter(|p| names.iter().any(|n| p.contains(n)))
            .collect();
        assert_eq!(panels.len(), 3, "{rows:?}");
        for panel in panels {
            assert!(names.iter().any(|n| panel.ends_with(n)), "{rows:?}");
        }
    }

    #[test]
    fn halves_are_drawn_clicked_and_resized() {
        use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
        let mouse = |app: &mut App, kind, column, row| {
            app.handle(Input::Mouse(MouseEvent {
                kind,
                column,
                row,
                modifiers: KeyModifiers::NONE,
            }));
        };
        let left = MouseButton::Left;
        let mut app = app("один\nдва\n");
        let rows = screen(&mut app, 80, 8);
        assert!(
            rows[1].starts_with("1 один"),
            "no tab bar for one file: {rows:?}"
        );
        press(&mut app, "ctrl+\\");
        let rows = screen(&mut app, 80, 8);
        let untitled = app.lang.strings().untitled;
        assert_eq!(rows[1].matches(untitled).count(), 2, "{rows:?}");
        assert_eq!(rows[2].matches("один").count(), 2, "{rows:?}");
        let divider = rows[2].chars().position(|c| c == '│').unwrap();
        assert_eq!(divider, 40);
        assert_eq!(app.focused_group(), 1);
        // Щелчок в другой половине переводит туда.
        mouse(&mut app, MouseEventKind::Down(left), 5, 3);
        mouse(&mut app, MouseEventKind::Up(left), 5, 3);
        assert_eq!(app.focused_group(), 0);
        // Границу тянут мышью.
        mouse(&mut app, MouseEventKind::Down(left), 40, 4);
        mouse(&mut app, MouseEventKind::Drag(left), 20, 4);
        mouse(&mut app, MouseEventKind::Up(left), 20, 4);
        let rows = screen(&mut app, 80, 8);
        assert_eq!(rows[2].chars().position(|c| c == '│'), Some(20), "{rows:?}");
        // Колёсико над другой половиной её не выбирает.
        mouse(&mut app, MouseEventKind::ScrollDown, 50, 4);
        assert_eq!(app.focused_group(), 0);
        // Знак закрытия правой вкладки закрывает её и половину.
        let close = rows[1].chars().skip(21).position(|c| c == '×').unwrap() as u16 + 21;
        mouse(&mut app, MouseEventKind::Down(left), close, 1);
        mouse(&mut app, MouseEventKind::Up(left), close, 1);
        assert_eq!(app.group_count(), 1);
        let rows = screen(&mut app, 80, 8);
        assert!(rows[1].starts_with("1 один"), "{rows:?}");
        for (width, height) in [(1, 1), (3, 3), (10, 2), (79, 5)] {
            press(&mut app, "ctrl+\\");
            screen(&mut app, width, height);
            press(&mut app, "ctrl+w");
        }
    }

    #[test]
    fn settings_show_values_and_the_path() {
        let mut app = app("текст\n");
        app.config_path = Some("/home/кто-то/.config/vkcode/config.toml".into());
        press(&mut app, "f9");
        let shown = screen(&mut app, 100, 24).join("\n");
        for text in [
            "Настройки",
            "Язык",
            "авто",
            "Тема",
            "dark",
            "Панель: ширина",
            "Номера строк (F6)",
            "Открыть файл настроек",
            "config.toml",
            "Enter: сохранить",
        ] {
            assert!(shown.contains(text), "{text}: {shown}");
        }
        press(&mut app, "down");
        press(&mut app, "right");
        assert!(screen(&mut app, 100, 24).join("").contains("light"));
        // На низком экране выбранное видно.
        press(&mut app, "end");
        let shown = screen(&mut app, 100, 8).join("\n");
        assert!(shown.contains("Открыть файл настроек"), "{shown}");
        for (width, height) in [(1, 1), (5, 3), (30, 4)] {
            screen(&mut app, width, height);
        }
    }

    #[test]
    fn help_fits_a_usual_terminal() {
        let mut app = app("");
        press(&mut app, "f1");
        let mut shown = screen(&mut app, 80, 24).join("\n");
        // Не поместившееся видно после прокрутки.
        press(&mut app, "pagedown");
        shown += &screen(&mut app, 80, 24).join("\n");
        assert!(app.help);
        for command in Command::ALL {
            assert!(
                shown.contains(app.lang.command(*command)),
                "{command:?}: {shown}"
            );
        }
    }
}
