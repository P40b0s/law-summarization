//! Порядок чтения колонок. Tesseract (`--psm 6`) читает страницу строками во всю ширину, и то, что стоит
//! справа на тех же строках, вклеивается в текст: штамп регистрации рядом с наименованием дает
//! «профилю «акушерство ЗАРЕГИСТРИРОВАНО и гинекология». Колонки находятся по рамкам слов: «желоб» -
//! промежуток между словами, совпадающий по горизонтали у нескольких соседних строк. Одиночный широкий
//! пробел (строка, выровненная по ширине) желобом не считается - в соседних строках на этом месте слова

use std::ops::Range;

use crate::{PageLayout, PageSymbol, Rotation};

/// столько соседних строк подряд должны иметь общий промежуток, чтобы он считался желобом
const GUTTER_LINES: usize = 3;
/// наименьшая ширина общего промежутка первых [`GUTTER_LINES`] строк, в высотах слова. В строках,
/// выровненных по ширине, пробелы бывают в 2 высоты и иногда совпадают у трех строк («река»), желоб
/// у штампа рядом с наименованием - 5..8 высот
const GUTTER_WIDTH: f32 = 3.0;
/// дальше желоб продолжается промежутками не уже стольких высот: строка штампа с рамкой подходит к
/// наименованию ближе
const GUTTER_CONTINUE: f32 = 1.0;
/// строки соседние, если между ними по вертикали не больше стольких высот слова: абзац ниже наименования
/// отделен пустой строкой и колонки не продолжает
const LINE_GAP: f32 = 1.0;
/// строка выше или ниже найденного желоба продолжает колонки, если ее промежуток перекрывает желоб хотя
/// бы на столько высот слова (или ни одно ее слово в желоб не заходит)
const EXTEND_OVERLAP: f32 = 0.5;

/// Слово: символы раскладки и рамка в правильной ориентации страницы
struct Word
{
    symbols: Range<usize>,
    rect: [f32; 4],
}

/// Колонки на строках `lines`: желоб `x` (левый и правый край) делит каждую строку на левую и правую часть
struct Gutter
{
    lines: Range<usize>,
    x: (f32, f32),
}

impl PageLayout
{
    /// Текст в порядке чтения колонок: на строках с желобом сначала левая колонка сверху вниз, потом
    /// правая. Символы те же (с рамками), меняются смещения. Колонок нет - `None`
    pub fn reading_order(&self) -> Option<PageLayout>
    {
        let (words, lines) = self.words();
        let height = median_height(&words)?;
        let gutters = gutters(&words, &lines, height);
        if gutters.is_empty()
        {
            return None;
        }
        let mut layout = PageLayout { text: String::with_capacity(self.text.len() + gutters.len() * 4), symbols: Vec::with_capacity(self.symbols.len()), rotation: self.rotation };
        let mut next = 0;
        for gutter in &gutters
        {
            for line in &lines[next..gutter.lines.start]
            {
                self.push_line(&mut layout, &words[line.clone()]);
            }
            let splits: Vec<usize> = lines[gutter.lines.clone()].iter().map(|line| split(&words[line.clone()], gutter.x)).collect();
            for (line, &at) in lines[gutter.lines.clone()].iter().zip(&splits)
            {
                self.push_line(&mut layout, &words[line.start..line.start + at]);
            }
            for (line, &at) in lines[gutter.lines.clone()].iter().zip(&splits)
            {
                self.push_line(&mut layout, &words[line.start + at..line.end]);
            }
            next = gutter.lines.end;
        }
        for line in &lines[next..]
        {
            self.push_line(&mut layout, &words[line.clone()]);
        }
        Some(layout)
    }

    /// Слова и строки (диапазоны слов). Текст раскладки: перед первым символом строки `\n`, слова - ` `
    fn words(&self) -> (Vec<Word>, Vec<Range<usize>>)
    {
        let mut words = Vec::new();
        let mut lines = Vec::new();
        let (mut word_start, mut line_start) = (0, 0);
        let mut rect = EMPTY;
        for (i, s) in self.symbols.iter().enumerate()
        {
            rect = union(rect, upright(s.rect, self.rotation));
            let piece = self.symbol_piece(i);
            let last = i + 1 == self.symbols.len();
            if last || piece.ends_with([' ', '\n'])
            {
                words.push(Word { symbols: word_start..i + 1, rect });
                word_start = i + 1;
                rect = EMPTY;
                if last || piece.ends_with('\n')
                {
                    lines.push(line_start..words.len());
                    line_start = words.len();
                }
            }
        }
        (words, lines)
    }

    /// текст символа `i` вместе с разделителем после него
    fn symbol_piece(&self, i: usize) -> &str
    {
        let end = self.symbols.get(i + 1).map_or(self.text.len(), |n| n.offset as usize);
        &self.text[self.symbols[i].offset as usize..end]
    }

    fn push_line(&self, layout: &mut PageLayout, words: &[Word])
    {
        if words.is_empty()
        {
            return;
        }
        layout.text.push('\n');
        for (k, word) in words.iter().enumerate()
        {
            if k > 0
            {
                layout.text.push(' ');
            }
            for i in word.symbols.clone()
            {
                layout.symbols.push(PageSymbol { offset: layout.text.len() as u32, rect: self.symbols[i].rect });
                layout.text.push_str(self.symbol_piece(i).trim_end_matches([' ', '\n']));
            }
        }
    }
}

const EMPTY: [f32; 4] = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];

fn union(a: [f32; 4], b: [f32; 4]) -> [f32; 4]
{
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

/// Рамка из исходной ориентации (как хранится в раскладке) в правильную: строки - по горизонтали
fn upright(rect: [f32; 4], rotation: Rotation) -> [f32; 4]
{
    let [l, t, r, b] = rect;
    match rotation
    {
        Rotation::None => rect,
        Rotation::Cw90 => [1.0 - b, l, 1.0 - t, r],
        Rotation::Cw180 => [1.0 - r, 1.0 - b, 1.0 - l, 1.0 - t],
        Rotation::Cw270 => [t, 1.0 - r, b, 1.0 - l],
    }
}

/// Медиана высоты слов: от нее все пороги (крупные рамки мусора со штампов и гербов ее не сдвигают)
fn median_height(words: &[Word]) -> Option<f32>
{
    let mut heights: Vec<f32> = words.iter().map(|w| w.rect[3] - w.rect[1]).filter(|h| *h > 0.0).collect();
    if heights.is_empty()
    {
        return None;
    }
    let middle = heights.len() / 2;
    Some(*heights.select_nth_unstable_by(middle, f32::total_cmp).1)
}

fn width(x: (f32, f32)) -> f32
{
    x.1 - x.0
}

fn overlap(a: (f32, f32), b: (f32, f32)) -> (f32, f32)
{
    (a.0.max(b.0), a.1.min(b.1))
}

/// Промежутки между соседними словами строки не уже `min`
fn gaps(words: &[Word], min: f32) -> impl Iterator<Item = (f32, f32)> + '_
{
    words.windows(2).map(|w| (w[0].rect[2], w[1].rect[0])).filter(move |&g| width(g) >= min)
}

fn line_rect(words: &[Word]) -> [f32; 4]
{
    words.iter().fold(EMPTY, |r, w| union(r, w.rect))
}

/// Желоба страницы: строки идут сверху вниз, желоба не пересекаются по строкам
fn gutters(words: &[Word], lines: &[Range<usize>], height: f32) -> Vec<Gutter>
{
    let rects: Vec<[f32; 4]> = lines.iter().map(|line| line_rect(&words[line.clone()])).collect();
    let adjacent = |upper: usize| rects[upper + 1][1] - rects[upper][3] <= LINE_GAP * height;
    let line = |i: usize| &words[lines[i].clone()];
    let (min, narrow) = (GUTTER_WIDTH * height, GUTTER_CONTINUE * height);
    let mut found: Vec<Gutter> = Vec::new();
    let mut i = 0;
    while i < lines.len()
    {
        // самый длинный ряд строк от i с общим промежутком
        let mut best: Option<(usize, (f32, f32))> = None;
        for gap in gaps(line(i), min)
        {
            let (mut end, mut x) = (i + 1, gap);
            while end < lines.len() && adjacent(end - 1)
            {
                let min = if end - i < GUTTER_LINES { min } else { narrow };
                let common = gaps(line(end), min).map(|g| overlap(x, g)).filter(|&o| width(o) >= min).max_by(|a, b| width(*a).total_cmp(&width(*b)));
                let Some(common) = common else { break };
                x = common;
                end += 1;
            }
            if end - i >= GUTTER_LINES && best.is_none_or(|(e, _)| end > e)
            {
                best = Some((end, x));
            }
        }
        let Some((mut end, x)) = best
        else
        {
            i += 1;
            continue;
        };
        // соседние строки без слов в желобе - те же колонки (у наименования первая строка часто без штампа)
        let extends = |i: usize| line(i).iter().all(|w| w.rect[2] <= x.0 || w.rect[0] >= x.1)
            || gaps(line(i), 0.0).any(|g| width(overlap(x, g)) >= EXTEND_OVERLAP * height);
        let floor = found.last().map_or(0, |g| g.lines.end);
        let mut start = i;
        while start > floor && adjacent(start - 1) && extends(start - 1)
        {
            start -= 1;
        }
        while end < lines.len() && adjacent(end - 1) && extends(end)
        {
            end += 1;
        }
        // соседняя строка (без пустой строки между) перекрывает желоб словами - он внутри абзаца: «река»
        // в узкой колонке, выровненной по ширине, а не колонки
        if (start > floor && adjacent(start - 1)) || (end < lines.len() && adjacent(end - 1))
        {
            i += 1;
            continue;
        }
        found.push(Gutter { lines: start..end, x });
        i = end;
    }
    found
}

/// Сколько слов строки слева от желоба: до промежутка, больше всех перекрывающего желоб, а без такого
/// промежутка (все слова по одну сторону) - по центрам слов
fn split(words: &[Word], x: (f32, f32)) -> usize
{
    words.windows(2).enumerate()
        .map(|(k, w)| (k + 1, width(overlap(x, (w[0].rect[2], w[1].rect[0])))))
        .filter(|&(_, o)| o > 0.0)
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map_or_else(|| words.iter().take_while(|w| (w.rect[0] + w.rect[2]) / 2.0 < (x.0 + x.1) / 2.0).count(), |(k, _)| k)
}

#[cfg(test)]
mod tests
{
    use super::*;

    /// раскладка из строк слов: слово - текст и рамка, символы делят рамку слова поровну по ширине
    fn layout(lines: &[&[(&str, [f32; 4])]]) -> PageLayout
    {
        let mut layout = PageLayout { text: String::new(), symbols: Vec::new(), rotation: Rotation::None };
        for line in lines
        {
            layout.text.push('\n');
            for (k, (word, rect)) in line.iter().enumerate()
            {
                if k > 0
                {
                    layout.text.push(' ');
                }
                let n = word.chars().count() as f32;
                for (j, c) in word.chars().enumerate()
                {
                    let step = (rect[2] - rect[0]) / n;
                    let left = rect[0] + step * j as f32;
                    layout.symbols.push(PageSymbol { offset: layout.text.len() as u32, rect: [left, rect[1], left + step, rect[3]] });
                    layout.text.push(c);
                }
            }
        }
        layout
    }

    fn row(y: f32, words: &[(&'static str, f32, f32)]) -> Vec<(&'static str, [f32; 4])>
    {
        words.iter().map(|&(w, l, r)| (w, [l, y, r, y + 0.01])).collect()
    }

    /// строка с высотой слов как у скана 300 dpi (0.014 страницы)
    fn tall(y: f32, words: &[(&'static str, f32, f32)]) -> Vec<(&'static str, [f32; 4])>
    {
        words.iter().map(|&(w, l, r)| (w, [l, y, r, y + 0.014])).collect()
    }

    #[test]
    fn stamp_beside_title_goes_after_it()
    {
        // наименование слева (вторая строка - выровнена по ширине, широкий пробел), справа штамп,
        // ниже - абзац во всю ширину
        let lines = [
            row(0.300, &[("Об", 0.10, 0.13), ("организации", 0.14, 0.30), ("помощи", 0.32, 0.50)]),
            row(0.315, &[("по", 0.10, 0.12), ("профилю", 0.30, 0.50), ("ЗАРЕГИСТРИРОВАНО", 0.60, 0.88)]),
            row(0.330, &[("в", 0.10, 0.11), ("медицинских", 0.13, 0.50), ("19", 0.62, 0.66), ("ноября", 0.68, 0.80)]),
            row(0.345, &[("организациях", 0.10, 0.50), ("Регистрационный", 0.60, 0.80)]),
            row(0.360, &[("республики", 0.10, 0.30), ("№", 0.61, 0.63)]),
            row(0.400, &[("В", 0.15, 0.16), ("соответствии", 0.18, 0.40), ("с", 0.42, 0.43), ("пунктом", 0.45, 0.60), ("5", 0.62, 0.63)]),
        ];
        let lines: Vec<&[(&str, [f32; 4])]> = lines.iter().map(Vec::as_slice).collect();
        let original = layout(&lines);
        let ordered = original.reading_order().unwrap();
        assert_eq!(ordered.text, "\nОб организации помощи\nпо профилю\nв медицинских\nорганизациях\nреспублики\
            \nЗАРЕГИСТРИРОВАНО\n19 ноября\nРегистрационный\n№\nВ соответствии с пунктом 5");
        // символы те же, с теми же рамками
        assert_eq!(ordered.symbols.len(), original.symbols.len());
        let rect_of = |layout: &PageLayout, c: char| layout.symbols.iter().find(|s| layout.text[s.offset as usize..].starts_with(c)).unwrap().rect;
        assert_eq!(rect_of(&ordered, 'З'), rect_of(&original, 'З'));
    }

    #[test]
    fn justified_text_has_no_columns()
    {
        // широкие пробелы в разных местах соседних строк
        let lines = [
            row(0.300, &[("объектов", 0.10, 0.20), ("незавершенного", 0.35, 0.50)]),
            row(0.315, &[("строительства,", 0.10, 0.28), ("машино-мест", 0.30, 0.45), ("на", 0.48, 0.50)]),
            row(0.330, &[("территории", 0.10, 0.25), ("Республики", 0.27, 0.40), ("Хакасия", 0.42, 0.50)]),
        ];
        let lines: Vec<&[(&str, [f32; 4])]> = lines.iter().map(Vec::as_slice).collect();
        assert!(layout(&lines).reading_order().is_none());
        // «река»: пробелы трех строк совпадают на 2 высоты (наименование 1901202611230002)
        let lines = [
            row(0.375, &[("земельных", 0.147, 0.246), ("отношений", 0.280, 0.384), ("Республики", 0.417, 0.526)]),
            row(0.390, &[("Хакасия", 0.148, 0.223), ("от", 0.245, 0.265), ("29.11.2023", 0.286, 0.383), ("№", 0.405, 0.426), ("020-90-п", 0.448, 0.527)]),
            row(0.405, &[("«Об", 0.148, 0.184), ("утверждении", 0.240, 0.362), ("результатов", 0.418, 0.527)]),
        ];
        let lines: Vec<&[(&str, [f32; 4])]> = lines.iter().map(Vec::as_slice).collect();
        assert!(layout(&lines).reading_order().is_none());
    }

    #[test]
    fn river_inside_paragraph_is_not_gutter()
    {
        // узкое наименование, выровненное по ширине: в строках из двух слов пробелы по 3 высоты на одном
        // месте, но строки выше и ниже идут без пустой строки и перекрывают их (1300202612020012)
        let lines = [
            tall(0.422, &[("Республики", 0.154, 0.271), ("Мордовия", 0.300, 0.402), ("гранта", 0.431, 0.495), ("в", 0.523, 0.532)]),
            tall(0.442, &[("форме", 0.155, 0.217), ("субсидии", 0.256, 0.349), ("Федеральному", 0.388, 0.533)]),
            tall(0.462, &[("государственному", 0.155, 0.337), ("бюджетному", 0.406, 0.533)]),
            tall(0.481, &[("образовательному", 0.155, 0.336), ("учреждению", 0.408, 0.533)]),
            tall(0.500, &[("высшего", 0.155, 0.240), ("образования", 0.411, 0.533)]),
            tall(0.518, &[("«Национальный", 0.155, 0.316), ("исследовательский", 0.344, 0.533)]),
            tall(0.537, &[("Мордовский", 0.155, 0.280), ("государственный", 0.361, 0.533)]),
            tall(0.557, &[("университет", 0.155, 0.278), ("им.", 0.294, 0.325), ("Н.П.", 0.342, 0.387), ("Огарёва»", 0.404, 0.495)]),
        ];
        let lines: Vec<&[(&str, [f32; 4])]> = lines.iter().map(Vec::as_slice).collect();
        assert!(layout(&lines).reading_order().is_none());
    }

    #[test]
    fn stamp_above_title_stays_in_place()
    {
        // штамп над наименованием и на наименовании (слово штампа поверх строки) - колонок нет
        let lines = [
            row(0.250, &[("ЗАРЕГИСТРИРОВАНО", 0.30, 0.60)]),
            row(0.265, &[("19", 0.32, 0.36), ("ноября", 0.38, 0.50)]),
            row(0.280, &[("Об", 0.10, 0.13), ("организации", 0.14, 0.30), ("Регистрационный", 0.31, 0.55), ("помощи", 0.56, 0.70)]),
            row(0.295, &[("по", 0.10, 0.12), ("профилю", 0.14, 0.30), ("акушерство", 0.32, 0.70)]),
        ];
        let lines: Vec<&[(&str, [f32; 4])]> = lines.iter().map(Vec::as_slice).collect();
        assert!(layout(&lines).reading_order().is_none());
    }

    #[test]
    fn rotated_rect_is_upright()
    {
        // левый верхний угол исходной страницы после поворота на 90 - правый верхний
        assert_eq!(upright([0.0, 0.0, 0.1, 0.2], Rotation::Cw90), [0.8, 0.0, 1.0, 0.1]);
        assert_eq!(upright([0.0, 0.0, 0.1, 0.2], Rotation::Cw180), [0.9, 0.8, 1.0, 1.0]);
        assert_eq!(upright([0.0, 0.0, 0.1, 0.2], Rotation::Cw270), [0.0, 0.9, 0.2, 1.0]);
    }
}
