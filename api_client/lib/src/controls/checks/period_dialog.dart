import 'package:flutter/material.dart';
import 'package:intl/date_symbol_data_local.dart';
import 'package:intl/intl.dart';
import 'package:table_calendar/table_calendar.dart';

///Период ручной проверки в одном календаре: первый клик - начало, второй - конец (один клик - один день).
///Месяц и год выбираются списками в заголовке, кнопка «Проверить» внизу. Длину периода проверяет сервер
///(checker.max_period_days). [action] и [actionIcon] - кнопка подтверждения (для статистики - «Показать»)
Future<DateTimeRange?> showCheckPeriodDialog(BuildContext context, {required DateTime firstDate, required DateTime lastDate,
  required DateTimeRange initial, String action = 'Проверить', IconData actionIcon = Icons.play_arrow}) async
{
  await initializeDateFormatting('ru_RU');
  if (!context.mounted) return null;
  return showDialog<DateTimeRange>(context: context, builder: (_) => _PeriodDialog(firstDate: firstDate, lastDate: lastDate, initial: initial,
    action: action, actionIcon: actionIcon));
}

const _locale = 'ru_RU';

DateTime _local(DateTime d) => DateTime(d.year, d.month, d.day);
const _dayFont = 20.0;

class _PeriodDialog extends StatefulWidget
{
  final DateTime firstDate;
  final DateTime lastDate;
  final DateTimeRange initial;
  final String action;
  final IconData actionIcon;
  const _PeriodDialog({required this.firstDate, required this.lastDate, required this.initial, required this.action, required this.actionIcon});
  @override
  State<_PeriodDialog> createState() => _PeriodDialogState();
}

class _PeriodDialogState extends State<_PeriodDialog>
{
  late DateTime? _start = widget.initial.start;
  late DateTime? _end = widget.initial.end;
  late DateTime _focused = widget.initial.end;

  ///месяц в пределах firstDate..lastDate
  void _showMonth(int year, int month)
  {
    var day = DateTime(year, month, 1);
    if (day.isBefore(widget.firstDate)) day = widget.firstDate;
    if (day.isAfter(widget.lastDate)) day = widget.lastDate;
    setState(() => _focused = day);
  }

  Widget _header(DateTime month)
  {
    final style = Theme.of(context).textTheme.titleLarge;
    final first = widget.firstDate, last = widget.lastDate;
    String name(int m) => toBeginningOfSentenceCase(DateFormat.LLLL(_locale).format(DateTime(2000, m)));
    return Row(
      mainAxisAlignment: MainAxisAlignment.center,
      children: [
        DropdownButton<int>(
          value: month.month,
          style: style,
          underline: const SizedBox.shrink(),
          items: [
            for (var m = 1; m <= 12; m++)
              if (!DateTime(month.year, m + 1, 0).isBefore(first) && !DateTime(month.year, m).isAfter(last))
                DropdownMenuItem(value: m, child: Text(name(m))),
          ],
          onChanged: (m) => _showMonth(month.year, m!),
        ),
        const SizedBox(width: 16),
        DropdownButton<int>(
          value: month.year,
          style: style,
          underline: const SizedBox.shrink(),
          items: [for (var y = last.year; y >= first.year; y--) DropdownMenuItem(value: y, child: Text('$y'))],
          onChanged: (y) => _showMonth(y!, month.month),
        ),
      ],
    );
  }

  @override
  Widget build(BuildContext context)
  {
    final scheme = Theme.of(context).colorScheme;
    final textTheme = Theme.of(context).textTheme;
    final start = _start;
    final end = _end ?? _start;
    final format = DateFormat('d MMMM y', _locale);
    return AlertDialog(
      title: const Text('Документы, опубликованные за период'),
      content: SizedBox(
        width: 560,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Text('Первый клик - начало периода, второй - конец', style: textTheme.bodyLarge?.copyWith(color: scheme.onSurfaceVariant)),
            const SizedBox(height: 8),
            TableCalendar<void>(
              locale: _locale,
              firstDay: widget.firstDate,
              lastDay: widget.lastDate,
              focusedDay: _focused,
              startingDayOfWeek: StartingDayOfWeek.monday,
              availableCalendarFormats: const {CalendarFormat.month: ''},
              sixWeekMonthsEnforced: true,
              rowHeight: 60,
              daysOfWeekHeight: 32,
              rangeSelectionMode: RangeSelectionMode.toggledOn,
              rangeStartDay: _start,
              rangeEndDay: _end,
              onRangeSelected: (start, end, focused) => setState(()
              {
                _start = start;
                _end = end;
                _focused = focused;
              }),
              onPageChanged: (focused) => setState(() => _focused = focused),
              headerStyle: const HeaderStyle(formatButtonVisible: false, titleCentered: true),
              daysOfWeekStyle: DaysOfWeekStyle(
                //две буквы: Пн, Вт, ... (стандартные однобуквенные путаются)
                dowTextFormatter: (date, locale) => toBeginningOfSentenceCase(DateFormat.E(locale).format(date)),
                weekdayStyle: TextStyle(fontSize: 17, fontWeight: FontWeight.w600, color: scheme.onSurface),
                weekendStyle: TextStyle(fontSize: 17, fontWeight: FontWeight.w600, color: scheme.error),
              ),
              calendarStyle: CalendarStyle(
                outsideDaysVisible: true,
                defaultTextStyle: const TextStyle(fontSize: _dayFont),
                weekendTextStyle: TextStyle(fontSize: _dayFont, color: scheme.error),
                outsideTextStyle: TextStyle(fontSize: _dayFont, color: scheme.outline),
                disabledTextStyle: TextStyle(fontSize: _dayFont, color: scheme.outlineVariant),
                todayTextStyle: TextStyle(fontSize: _dayFont, color: scheme.primary, fontWeight: FontWeight.bold),
                todayDecoration: BoxDecoration(shape: BoxShape.circle, border: Border.all(color: scheme.primary, width: 2)),
                rangeStartTextStyle: TextStyle(fontSize: _dayFont, color: scheme.onPrimary),
                rangeEndTextStyle: TextStyle(fontSize: _dayFont, color: scheme.onPrimary),
                withinRangeTextStyle: TextStyle(fontSize: _dayFont, color: scheme.onPrimaryContainer),
                rangeStartDecoration: BoxDecoration(shape: BoxShape.circle, color: scheme.primary),
                rangeEndDecoration: BoxDecoration(shape: BoxShape.circle, color: scheme.primary),
                rangeHighlightColor: scheme.primaryContainer,
                rangeHighlightScale: 0.9,
              ),
              calendarBuilders: CalendarBuilders(headerTitleBuilder: (context, month) => _header(month)),
            ),
            const SizedBox(height: 12),
            Text(
              start == null || end == null
                ? 'Выберите день или период'
                : start == end
                  ? format.format(start)
                  : '${format.format(start)} — ${format.format(end)}, дней: ${end.difference(start).inDays + 1}',
              style: textTheme.titleMedium,
            ),
          ],
        ),
      ),
      actionsAlignment: MainAxisAlignment.center,
      actions: [
        TextButton(onPressed: () => Navigator.pop(context), child: const Text('Отмена', style: TextStyle(fontSize: 17))),
        FilledButton.icon(
          icon: Icon(widget.actionIcon),
          label: Text(widget.action, style: const TextStyle(fontSize: 17)),
          //table_calendar отдает даты в UTC, в клиенте периоды в местных датах
          onPressed: start == null || end == null ? null : () => Navigator.pop(context, DateTimeRange(start: _local(start), end: _local(end))),
        ),
      ],
    );
  }
}
