//! Штампы в рамке (регистрация в минюсте, «ЗАРЕГИСТРИРОВАНО», входящий номер) рядом с наименованием:
//! Tesseract склеивает строки штампа со строками наименования. Рамка находится как связная компонента
//! темных пикселей - большая, а пиксели почти все по краям ее прямоугольника (у таблицы - внутренние линии),
//! и закрашивается вместе с содержимым

use crate::GrayPage;

/// темнее - чернила (страницы портала двухцветные)
const INK: u8 = 128;

/// Что считается рамкой штампа. Размеры - доли страницы, доли - 0..1
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameSettings
{
    /// рамка не меньше (ширина, высота): штамп, а не подчеркивание или рамка буквы
    pub min_size: [f32; 2],
    /// рамка не больше: рамка всей страницы или бланка не штамп
    pub max_size: [f32; 2],
    /// доля пикселей компоненты у краев прямоугольника: у рамки почти все, у таблицы и подписи меньше
    pub edge_share: f32,
    /// сторона считается есть, если заполнена не меньше
    pub side_fill: f32,
    /// сколько сторон должно быть (верх штампа бывает оборван)
    pub min_sides: u8,
    /// разрывы линии рамки до стольких дюймов закрываются (тонкая рамка в двухцветной странице - пунктир)
    pub gap_inch: f32,
}

impl Default for FrameSettings
{
    fn default() -> Self
    {
        Self { min_size: [0.12, 0.03], max_size: [0.7, 0.4], edge_share: 0.9, side_fill: 0.6, min_sides: 3, gap_inch: 1.0 / 150.0 }
    }
}

/// ширина края прямоугольника (доля меньшей стороны), в котором лежат пиксели рамки
const EDGE: f32 = 0.08;

/// Закрашивает штампы в рамке, возвращает их прямоугольники (left, top, right, bottom в пикселях).
/// Два прохода: по чернилам как есть (рукописная дата или номер, касающиеся рамки, после утолщения сливаются
/// с ней) и по утолщенным (тонкая рамка в двухцветной странице - пунктир)
pub fn erase_frames(page: &mut GrayPage, settings: &FrameSettings) -> Vec<[u32; 4]>
{
    let (w, h) = (page.width as usize, page.height as usize);
    let raw: Vec<bool> = page.pixels.iter().map(|&p| p < INK).collect();
    let mut frames = find_frames(&raw, w, h, settings);
    drop(raw);
    let closed = if settings.gap_inch > 0.0 { find_frames(&closed_ink(page, settings.gap_inch), w, h, settings) } else { Vec::new() };
    for frame in closed
    {
        if !frames.iter().any(|f| overlap(f, &frame))
        {
            frames.push(frame);
        }
    }
    for &[l, t, r, b] in &frames
    {
        for row in page.pixels.chunks_exact_mut(w).skip(t as usize).take((b - t + 1) as usize)
        {
            row[l as usize..=r as usize].fill(255);
        }
    }
    frames
}

fn overlap(a: &[u32; 4], b: &[u32; 4]) -> bool
{
    a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3]
}

/// Рамки среди связных компонент чернил `ink` (`w * h`)
fn find_frames(ink: &[bool], w: usize, h: usize, settings: &FrameSettings) -> Vec<[u32; 4]>
{
    let mut frames = Vec::new();
    let ([min_w, min_h], [max_w, max_h]) = (settings.min_size, settings.max_size);
    components(ink, w, h, |component, [l, t, r, b]|
    {
        let (bw, bh) = ((r - l + 1) as f32, (b - t + 1) as f32);
        if bw >= min_w * w as f32 && bh >= min_h * h as f32 && bw <= max_w * w as f32 && bh <= max_h * h as f32
            && is_frame(component, w, [l, t, r, b], settings)
        {
            frames.push([l as u32, t as u32, r as u32, b as u32]);
        }
    });
    frames
}

/// Связные компоненты чернил `ink` (`w * h`, 8 соседей): индексы пикселей и прямоугольник `[l, t, r, b]`
fn components(ink: &[bool], w: usize, h: usize, mut each: impl FnMut(&[u32], [usize; 4]))
{
    let mut seen = vec![false; w * h];
    let mut stack = Vec::new();
    let mut component = Vec::new();
    for start in 0..w * h
    {
        if seen[start] || !ink[start]
        {
            continue;
        }
        component.clear();
        seen[start] = true;
        stack.push(start);
        let (mut l, mut t, mut r, mut b) = (usize::MAX, usize::MAX, 0, 0);
        while let Some(i) = stack.pop()
        {
            component.push(i as u32);
            let (x, y) = (i % w, i / w);
            (l, t, r, b) = (l.min(x), t.min(y), r.max(x), b.max(y));
            for (dx, dy) in [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)]
            {
                let (nx, ny) = (x as isize + dx, y as isize + dy);
                if nx < 0 || ny < 0 || nx >= w as isize || ny >= h as isize
                {
                    continue;
                }
                let n = ny as usize * w + nx as usize;
                if !seen[n] && ink[n]
                {
                    seen[n] = true;
                    stack.push(n);
                }
            }
        }
        each(&component, [l, t, r, b]);
    }
}

/// Очистка страницы перед распознаванием (для сравнения наименования, не для текста в кэше)
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PageCleanup
{
    /// штампы в рамке закрашиваются вместе с содержимым ([`erase_frames`])
    pub frames: Option<FrameSettings>,
    /// пыль скана не больше стольких дюймов убирается ([`despeckle`]), 0 - не убирается
    pub speck_inch: f32,
    /// уголки вокруг наименования `┌ ┐` убираются ([`erase_corners`])
    pub corners: bool,
}

impl PageCleanup
{
    /// Сначала штампы и уголки (пыль у рамки - часть ее компоненты), потом пыль. Возвращает (штампов, уголков, пылинок)
    pub fn apply(&self, page: &mut GrayPage) -> (usize, usize, usize)
    {
        let frames = self.frames.map_or(0, |settings| erase_frames(page, &settings).len());
        let corners = if self.corners { erase_corners(page) } else { 0 };
        let specks = if self.speck_inch > 0.0 { despeckle(page, self.speck_inch) } else { 0 };
        (frames, corners, specks)
    }

    pub fn is_empty(&self) -> bool
    {
        self.frames.is_none() && self.speck_inch <= 0.0 && !self.corners
    }
}

/// Убирает пыль скана (зашумленные сканы - тысячи точек в 1-3 пикселя, Tesseract читает их как `. -. |`
/// внутри строк): компоненты чернил не больше `max_inch` по обеим сторонам. Точка и запятая текста больше
/// (~0.5 мм). Возвращает, сколько пикселей убрано
pub fn despeckle(page: &mut GrayPage, max_inch: f32) -> usize
{
    let (w, h) = (page.width as usize, page.height as usize);
    // сторона компоненты в пикселях не больше max
    let max = (max_inch * page.ppi as f32).round() as usize;
    let ink: Vec<bool> = page.pixels.iter().map(|&p| p < INK).collect();
    let mut specks = Vec::new();
    components(&ink, w, h, |component, [l, t, r, b]|
    {
        if r - l < max && b - t < max
        {
            specks.extend_from_slice(component);
        }
    });
    for &i in &specks
    {
        page.pixels[i as usize] = 255;
    }
    specks.len()
}

/// сторона уголка, дюймы: меньше - буква или знак, больше - не уголок (~4 мм у Пермского края)
const CORNER_SIZE: [f32; 2] = [0.06, 0.5];
/// уголок из тонких линий: пикселей не больше такой доли прямоугольника (у жирной «Г» больше)
const CORNER_FILL: f32 = 0.25;
/// пара уголков - на одной высоте (разница не больше стороны) и не ближе такой доли ширины страницы
const CORNER_PAIR_DISTANCE: f32 = 0.15;

/// Убирает уголки вокруг наименования (`┌` `┐` вверху, `└` `┘` внизу): Tesseract читает их как буквы внутри
/// наименования. Уголок - маленькая тонкая компонента, почти все пиксели на двух смежных сторонах прямоугольника.
/// Убираются только пары - зеркальные уголки на одной высоте (одиночная «Г» в тексте пары не образует).
/// Возвращает, сколько уголков убрано
pub fn erase_corners(page: &mut GrayPage) -> usize
{
    let (w, h) = (page.width as usize, page.height as usize);
    let ppi = page.ppi as f32;
    let (min, max) = ((CORNER_SIZE[0] * ppi) as usize, (CORNER_SIZE[1] * ppi) as usize);
    let ink: Vec<bool> = page.pixels.iter().map(|&p| p < INK).collect();
    // (сверху, слева, прямоугольник, пиксели)
    let mut corners: Vec<(bool, bool, [usize; 4], Vec<u32>)> = Vec::new();
    components(&ink, w, h, |component, [l, t, r, b]|
    {
        let (bw, bh) = (r - l + 1, b - t + 1);
        if bw < min || bh < min || bw > max || bh > max || bw > 3 * bh || bh > 3 * bw
            || component.len() as f32 > CORNER_FILL * (bw * bh) as f32
        {
            return;
        }
        if let Some((top, left)) = corner_shape(component, w, [l, t, r, b])
        {
            corners.push((top, left, [l, t, r, b], component.to_vec()));
        }
    });
    let distance = (CORNER_PAIR_DISTANCE * w as f32) as usize;
    let mut erase = vec![false; corners.len()];
    for (i, (top, left, a, _)) in corners.iter().enumerate()
    {
        if !left
        {
            continue;
        }
        // зеркальный уголок справа на той же высоте
        let side = (a[3] - a[1]).max(a[2] - a[0]);
        if let Some(j) = corners.iter().position(|(t2, l2, b, _)| t2 == top && !l2 && b[0] >= a[2] + distance
            && (if *top { b[1].abs_diff(a[1]) } else { b[3].abs_diff(a[3]) }) <= side)
        {
            erase[i] = true;
            erase[j] = true;
        }
    }
    let mut erased = 0;
    for ((_, _, _, pixels), _) in corners.iter().zip(&erase).filter(|(_, e)| **e)
    {
        for &i in pixels
        {
            page.pixels[i as usize] = 255;
        }
        erased += 1;
    }
    erased
}

/// Форма уголка: почти все пиксели на двух смежных сторонах прямоугольника, обе заполнены.
/// `Some((сверху, слева))` - где горизонтальная и вертикальная линии
fn corner_shape(component: &[u32], w: usize, [l, t, r, b]: [usize; 4]) -> Option<(bool, bool)>
{
    let edge = ((r - l).min(b - t) / 5).max(2);
    let (bw, bh) = (r - l + 1, b - t + 1);
    let mut sides = [vec![false; bw], vec![false; bw], vec![false; bh], vec![false; bh]];
    // пиксели на каждой паре смежных сторон: верх-лево, верх-право, низ-лево, низ-право
    let mut on = [0usize; 4];
    for &i in component
    {
        let (x, y) = (i as usize % w, i as usize / w);
        let (top, bottom, left, right) = (y < t + edge, y > b - edge, x < l + edge, x > r - edge);
        if top { sides[0][x - l] = true; }
        if bottom { sides[1][x - l] = true; }
        if left { sides[2][y - t] = true; }
        if right { sides[3][y - t] = true; }
        for (k, near) in [top || left, top || right, bottom || left, bottom || right].into_iter().enumerate()
        {
            on[k] += usize::from(near);
        }
    }
    let filled = |side: &Vec<bool>| side.iter().filter(|&&v| v).count() * 10 >= side.len() * 8;
    let full = [filled(&sides[0]), filled(&sides[1]), filled(&sides[2]), filled(&sides[3])];
    // противоположная вертикаль или горизонталь заполнена - рамка или буква «П», «Н», а не уголок
    if (full[0] && full[1]) || (full[2] && full[3])
    {
        return None;
    }
    [(true, true, 0), (true, false, 1), (false, true, 2), (false, false, 3)].into_iter()
        .find(|&(top, left, k)| full[if top { 0 } else { 1 }] && full[if left { 2 } else { 3 }] && on[k] * 10 >= component.len() * 9)
        .map(|(top, left, _)| (top, left))
}

/// Пиксели компоненты лежат по краям прямоугольника `[l, t, r, b]` и заполняют не меньше `min_sides` его сторон
fn is_frame(component: &[u32], w: usize, [l, t, r, b]: [usize; 4], settings: &FrameSettings) -> bool
{
    let edge = (EDGE * (r - l).min(b - t) as f32).max(2.0) as usize;
    // заполнение сторон: отмечается, какие позиции вдоль стороны покрыты
    let (bw, bh) = (r - l + 1, b - t + 1);
    let mut sides = [vec![false; bw], vec![false; bw], vec![false; bh], vec![false; bh]];
    let mut on_edge = 0usize;
    for &i in component
    {
        let (x, y) = (i as usize % w, i as usize / w);
        let (top, bottom, left, right) = (y < t + edge, y > b - edge, x < l + edge, x > r - edge);
        if top { sides[0][x - l] = true; }
        if bottom { sides[1][x - l] = true; }
        if left { sides[2][y - t] = true; }
        if right { sides[3][y - t] = true; }
        on_edge += usize::from(top || bottom || left || right);
    }
    let filled = sides.iter().filter(|s| s.iter().filter(|&&v| v).count() as f32 >= settings.side_fill * s.len() as f32).count();
    on_edge as f32 >= settings.edge_share * component.len() as f32 && filled >= usize::from(settings.min_sides)
}

/// Чернила, утолщенные на половину `gap_inch` во все стороны: пунктир рамки становится сплошной линией.
/// Расширение раздельно по строкам и столбцам - O(w * h * радиус)
fn closed_ink(page: &GrayPage, gap_inch: f32) -> Vec<bool>
{
    let (w, h) = (page.width as usize, page.height as usize);
    let radius = ((gap_inch * page.ppi as f32 / 2.0).ceil() as usize).max(1);
    let mut rows = vec![false; w * h];
    for (y, row) in page.pixels.chunks_exact(w).enumerate()
    {
        for x in (0..w).filter(|&x| row[x] < INK)
        {
            rows[y * w + x.saturating_sub(radius)..y * w + (x + radius + 1).min(w)].fill(true);
        }
    }
    let mut ink = vec![false; w * h];
    for y in 0..h
    {
        for x in (0..w).filter(|&x| rows[y * w + x])
        {
            for yy in y.saturating_sub(radius)..(y + radius + 1).min(h)
            {
                ink[yy * w + x] = true;
            }
        }
    }
    ink
}

#[cfg(test)]
mod tests
{
    use super::*;

    /// белая страница A4 при 100 dpi
    fn page() -> GrayPage
    {
        GrayPage { pixels: vec![255; 827 * 1169], width: 827, height: 1169, ppi: 100 }
    }

    fn line(page: &mut GrayPage, [l, t, r, b]: [u32; 4], step: u32)
    {
        for y in (t..=b).step_by(if b > t { step as usize } else { 1 })
        {
            for x in (l..=r).step_by(if r > l { step as usize } else { 1 })
            {
                page.pixels[(y * page.width + x) as usize] = 0;
            }
        }
    }

    /// рамка без верхней стороны со «словом» внутри
    fn stamp(page: &mut GrayPage, [l, t, r, b]: [u32; 4], step: u32)
    {
        line(page, [l, b, r, b], step);
        line(page, [l, t, l, b], step);
        line(page, [r, t, r, b], step);
        line(page, [l + 20, t + 20, l + 60, t + 30], 1);
    }

    #[test]
    fn erases_stamp_with_three_sides()
    {
        let mut page = page();
        stamp(&mut page, [450, 200, 750, 300], 1);
        let frames = erase_frames(&mut page, &FrameSettings::default());
        assert_eq!(frames, [[450, 200, 750, 300]]);
        assert!(page.pixels.iter().all(|&p| p == 255), "штамп закрашен вместе с содержимым");
    }

    #[test]
    fn dotted_frame_needs_gap_closing()
    {
        let mut page = page();
        // точка через пиксель: компонента - одна точка
        stamp(&mut page, [450, 200, 750, 300], 2);
        let no_gap = FrameSettings { gap_inch: 0.0, ..FrameSettings::default() };
        assert!(erase_frames(&mut page.image_copy(), &no_gap).is_empty());
        assert_eq!(erase_frames(&mut page, &FrameSettings::default()).len(), 1);
    }

    #[test]
    fn despeckle_keeps_punctuation()
    {
        // 300 dpi: пыль 1-3 пикселя, точка текста ~6x6
        let mut page = GrayPage { pixels: vec![255; 300 * 300], width: 300, height: 300, ppi: 300 };
        line(&mut page, [10, 10, 10, 10], 1);
        line(&mut page, [20, 20, 22, 22], 1);
        line(&mut page, [100, 100, 105, 105], 1);
        assert_eq!(despeckle(&mut page, 0.25 / 25.4), 1 + 9);
        assert_eq!(page.pixels.iter().filter(|&&p| p == 0).count(), 36, "точка осталась");
    }

    #[test]
    fn table_is_not_a_stamp()
    {
        let mut page = page();
        // таблица 3x3: внутренние линии - не у краев
        for i in 0..4
        {
            line(&mut page, [100, 400 + i * 50, 700, 400 + i * 50], 1);
            line(&mut page, [100 + i * 200, 400, 100 + i * 200, 550], 1);
        }
        assert!(erase_frames(&mut page, &FrameSettings::default()).is_empty());
    }

    #[test]
    fn erases_paired_corners_only()
    {
        let mut page = page();
        // ┌ ... ┐ вокруг наименования (линии 2 пикселя, сторона 15)
        line(&mut page, [100, 200, 115, 201], 1);
        line(&mut page, [100, 200, 101, 215], 1);
        line(&mut page, [600, 202, 615, 203], 1);
        line(&mut page, [614, 202, 615, 217], 1);
        // наименование между ними остается
        line(&mut page, [130, 210, 140, 220], 1);
        // одиночный уголок и жирная «Г» без пары - остаются
        line(&mut page, [100, 500, 115, 501], 1);
        line(&mut page, [100, 500, 101, 515], 1);
        line(&mut page, [300, 600, 315, 605], 1);
        line(&mut page, [300, 600, 305, 615], 1);
        let before = page.pixels.iter().filter(|&&p| p == 0).count();
        assert_eq!(erase_corners(&mut page), 2);
        let after = page.pixels.iter().filter(|&&p| p == 0).count();
        assert_eq!(before - after, 2 * (16 * 2 + 16 * 2 - 4));
        assert_eq!(page.pixels[(215 * page.width + 135) as usize], 0, "наименование не тронуто");
    }

    impl GrayPage
    {
        fn image_copy(&self) -> GrayPage
        {
            GrayPage { pixels: self.pixels.clone(), width: self.width, height: self.height, ppi: self.ppi }
        }
    }
}

