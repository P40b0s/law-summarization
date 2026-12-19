import 'package:api_client/src/bindings/signals/signals.dart';
import 'package:api_client/src/providers/checks_provider.dart';
import 'package:flutter/material.dart';
import 'package:intl/intl.dart';

final _date = DateFormat('dd.MM.yyyy');
final _dateTime = DateFormat('dd.MM.yyyy HH:mm');
///1 234 567 - разряды через пробел
final _count = NumberFormat.decimalPattern('ru');

String formatDate(String value)
{
  final date = DateTime.tryParse(value);
  return date == null ? value : _date.format(date);
}

String formatDateTime(String value)
{
  final date = DateTime.tryParse(value);
  return date == null ? value : _dateTime.format(date);
}

String reportPeriod(CheckReport report)
{
  final from = formatDate(report.dateFrom);
  final to = formatDate(report.dateTo);
  return from == to ? from : '$from – $to';
}

String reportStatusLabel(ReportStatus status) => switch (status)
{
  ReportStatus.queued => 'В очереди',
  ReportStatus.running => 'Выполняется',
  ReportStatus.done => 'Завершена',
  ReportStatus.failed => 'Ошибка',
  ReportStatus.cancelled => 'Отменена',
};

String triggerLabel(ReportTrigger trigger) => switch (trigger)
{
  ReportTrigger.schedule => 'по расписанию',
  ReportTrigger.manual => 'вручную',
};

String checkLabel(CheckKind kind) => switch (kind)
{
  CheckKind.blankPages => 'Пустые страницы',
  CheckKind.title => 'Наименование',
  CheckKind.pages => 'Страницы',
};

String checkStatusLabel(CheckStatus status) => switch (status)
{
  CheckStatus.passed => 'пройдена',
  CheckStatus.warning => 'сомнительно',
  CheckStatus.failed => 'ошибка в документе',
  CheckStatus.error => 'не удалось проверить',
  CheckStatus.skipped => 'пропущена',
};

Widget reportStatusIcon(CheckReport report)
{
  return switch (report.status)
  {
    ReportStatus.queued => const Icon(Icons.schedule, color: Colors.grey),
    ReportStatus.running => const SizedBox(width: 24, height: 24, child: CircularProgressIndicator(strokeWidth: 3)),
    ReportStatus.done => openProblems(report) > 0
      ? const Icon(Icons.report_problem, color: Colors.orange)
      : const Icon(Icons.check_circle, color: Colors.green),
    ReportStatus.failed => const Icon(Icons.error_outline, color: Colors.red),
    ReportStatus.cancelled => const Icon(Icons.cancel_outlined, color: Colors.grey),
  };
}

Color checkStatusColor(CheckStatus status) => switch (status)
{
  CheckStatus.passed => Colors.green,
  CheckStatus.warning => Colors.orange,
  CheckStatus.failed => Colors.red,
  CheckStatus.error => Colors.purple,
  CheckStatus.skipped => Colors.grey,
};

Widget checkStatusIcon(CheckStatus status)
{
  final icon = switch (status)
  {
    CheckStatus.passed => Icons.check_circle,
    CheckStatus.warning => Icons.warning_amber,
    CheckStatus.failed => Icons.cancel,
    CheckStatus.error => Icons.error_outline,
    CheckStatus.skipped => Icons.remove_circle_outline,
  };
  final label = switch (status)
  {
    CheckStatus.passed => 'Пройдена',
    CheckStatus.warning => 'Требует внимания',
    CheckStatus.failed => 'Не пройдена',
    CheckStatus.error => 'Не удалось проверить',
    CheckStatus.skipped => 'Не выполнялась',
  };
  return Tooltip(message: label, child: Icon(icon, color: checkStatusColor(status), size: 20));
}

///Фрагмент с отличием в квадратных скобках: `измене[н]ий`, пустые скобки - символов нет (показывается ∅)
///Похожесть в процентах. Неточное совпадение не округляется до 100%: в длинном наименовании одна
///опечатка - это 99.7%, при округлении она выглядела бы как полное совпадение
String similarityPercent(double similarity)
{
  if (similarity >= 1) return '100%';
  final tenths = (similarity * 1000).floor() / 10;
  return '${tenths.toStringAsFixed(tenths == tenths.roundToDouble() ? 0 : 1)}%';
}

TextSpan highlightDifference(String text, TextStyle base, TextStyle highlight)
{
  final spans = <InlineSpan>[];
  var rest = text;
  while (true)
  {
    final open = rest.indexOf('[');
    final close = open == -1 ? -1 : rest.indexOf(']', open);
    if (close == -1)
    {
      spans.add(TextSpan(text: rest));
      break;
    }
    if (open > 0) spans.add(TextSpan(text: rest.substring(0, open)));
    final diff = rest.substring(open + 1, close);
    spans.add(diff.isEmpty ? _missing(highlight, base) : TextSpan(text: diff, style: highlight));
    rest = rest.substring(close + 1);
  }
  return TextSpan(style: base, children: spans);
}

///Стиль отличия наименования: в списке отличий и в наименовании карточки
TextStyle differenceStyle() => TextStyle(color: Colors.red.shade700, fontWeight: FontWeight.bold, backgroundColor: Colors.red.withValues(alpha: 0.12));

///Текст с выделенными диапазонами (`start`/`end` - индексы строки Dart). Пустой диапазон - рамка на месте,
///где на странице лишние символы. Пересекающиеся и выходящие за текст диапазоны пропускаются
TextSpan highlightSpans(String text, Iterable<CardSpan> spans, TextStyle base, TextStyle highlight)
{
  final sorted = spans.where((s) => s.start <= s.end && s.end <= text.length).toList()
    ..sort((a, b) => a.start.compareTo(b.start));
  final children = <InlineSpan>[];
  var pos = 0;
  for (final span in sorted)
  {
    if (span.start < pos) continue;
    if (span.start > pos) children.add(TextSpan(text: text.substring(pos, span.start)));
    children.add(span.start == span.end ? _missing(highlight, base) : TextSpan(text: text.substring(span.start, span.end), style: highlight));
    pos = span.end;
  }
  if (pos < text.length) children.add(TextSpan(text: text.substring(pos)));
  return TextSpan(style: base, children: children);
}

///Пустые скобки: в этом месте символов нет (на странице пропущено то, что есть в карточке, или наоборот).
///Пустая рамка шириной в один символ того же шрифта
InlineSpan _missing(TextStyle highlight, TextStyle base)
{
  final color = highlight.color ?? Colors.red;
  final fontSize = base.fontSize ?? 15;
  return WidgetSpan(
    alignment: PlaceholderAlignment.middle,
    child: Tooltip(
      message: 'Здесь символов нет, а в другой строке на этом месте есть',
      child: Container(
        //ширина средней буквы: ~0.55 кегля
        width: fontSize * 0.55,
        height: fontSize * 1.1,
        margin: const EdgeInsets.symmetric(horizontal: 1),
        decoration: BoxDecoration(
          color: color.withValues(alpha: 0.12),
          border: Border.all(color: color, width: 1.5),
          borderRadius: BorderRadius.circular(2),
        ),
      ),
    ),
  );
}

///Прогресс выполняемого отчета. Цвета заданы явно: трек M3 по умолчанию (`secondaryContainer`) сливается
///с фоном выбранного отчета, а зазор и точка в конце трека выглядят как отдельная полоска
class ReportProgress extends StatelessWidget
{
  final CheckReport report;
  const ReportProgress({super.key, required this.report});

  @override
  Widget build(BuildContext context)
  {
    final scheme = Theme.of(context).colorScheme;
    return Padding(
      padding: const EdgeInsets.fromLTRB(16, 0, 16, 10),
      child: LinearProgressIndicator(
        value: reportProgress(report),
        minHeight: 6,
        borderRadius: BorderRadius.circular(3),
        color: scheme.primary,
        backgroundColor: scheme.surfaceContainerHighest,
        trackGap: 0,
        stopIndicatorRadius: 0,
        stopIndicatorColor: Colors.transparent,
      ),
    );
  }
}

///Доля проверенного: по страницам (документы бывают и по 1, и по 1000 страниц), у старых отчетов - по документам
double? reportProgress(CheckReport report)
{
  //отчет, начатый до подсчета только проверяемых страниц и продолженный, мог насчитать больше
  if (report.pages > 0) return (report.pagesProcessed / report.pages).clamp(0.0, 1.0);
  return report.documents == 0 ? null : report.processed / report.documents;
}

///Документы, страницы и проблемы отчета плашками. [compact] - без подписей (подписи во всплывающей подсказке)
class ReportStats extends StatelessWidget
{
  final CheckReport report;
  final bool compact;
  const ReportStats({super.key, required this.report, this.compact = false});

  ///пока не все проверено - «проверено / всего», иначе только всего
  static String _progress(int done, int total) =>
    done == total ? _count.format(total) : '${_count.format(done)} / ${_count.format(total)}';

  @override
  Widget build(BuildContext context)
  {
    final scheme = Theme.of(context).colorScheme;
    final problems = openProblems(report);
    return Wrap(
      spacing: 8,
      runSpacing: 6,
      children: [
        _Stat(
          icon: Icons.description_outlined,
          label: 'Документы',
          hint: 'Проверено документов из найденных',
          value: _progress(report.processed, report.documents),
          compact: compact,
        ),
        //у отчетов старой версии страницы не считались
        if (report.pages > 0)
          _Stat(
            icon: Icons.auto_stories_outlined,
            label: 'Страницы',
            hint: 'Проверено страниц из тех, что проверяются: у документов длиннее лимита только первая (наименование)',
            value: _progress(report.pagesProcessed, report.pages),
            compact: compact,
          ),
        _Stat(
          icon: problems > 0 ? Icons.report_problem : Icons.check_circle_outline,
          label: 'С проблемами',
          hint: report.verified > 0
            ? 'Документов, у которых хотя бы одна проверка не пройдена, без сверенных оператором (сверено: ${_count.format(report.verified)})'
            : 'Документов, у которых хотя бы одна проверка не пройдена',
          value: _count.format(problems),
          compact: compact,
          color: problems > 0 ? scheme.error : Colors.green.shade700,
        ),
      ],
    );
  }
}

class _Stat extends StatelessWidget
{
  final IconData icon;
  final String label;
  final String hint;
  final String value;
  final bool compact;
  final Color? color;
  const _Stat({required this.icon, required this.label, required this.hint, required this.value, required this.compact, this.color});

  @override
  Widget build(BuildContext context)
  {
    final scheme = Theme.of(context).colorScheme;
    final accent = color ?? scheme.primary;
    final size = compact ? 14.0 : 15.0;
    return Tooltip(
      message: compact ? '$label: $hint' : hint,
      child: Container(
        padding: EdgeInsets.symmetric(horizontal: compact ? 8 : 10, vertical: compact ? 3 : 5),
        decoration: BoxDecoration(
          color: accent.withValues(alpha: 0.10),
          borderRadius: BorderRadius.circular(20),
          border: Border.all(color: accent.withValues(alpha: 0.35)),
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(icon, size: compact ? 16 : 18, color: accent),
            const SizedBox(width: 5),
            Text.rich(TextSpan(children: [
              if (!compact) TextSpan(text: '$label  ', style: TextStyle(fontSize: size, color: scheme.onSurfaceVariant)),
              TextSpan(text: value, style: TextStyle(fontSize: size, fontWeight: FontWeight.w600, color: scheme.onSurface, fontFeatures: const [FontFeature.tabularFigures()])),
            ])),
          ],
        ),
      ),
    );
  }
}
