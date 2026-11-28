import 'package:api_client/src/bindings/signals/signals.dart';
import 'package:flutter/material.dart';
import 'package:intl/intl.dart';

final _date = DateFormat('dd.MM.yyyy');
final _dateTime = DateFormat('dd.MM.yyyy HH:mm');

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
};

Widget reportStatusIcon(CheckReport report)
{
  return switch (report.status)
  {
    ReportStatus.queued => const Icon(Icons.schedule, color: Colors.grey),
    ReportStatus.running => const SizedBox(width: 24, height: 24, child: CircularProgressIndicator(strokeWidth: 3)),
    ReportStatus.done => report.problems > 0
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
TextSpan highlightDifference(String text, TextStyle base, TextStyle highlight)
{
  final spans = <TextSpan>[];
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
    spans.add(TextSpan(text: diff.isEmpty ? '∅' : diff, style: highlight));
    rest = rest.substring(close + 1);
  }
  return TextSpan(style: base, children: spans);
}
