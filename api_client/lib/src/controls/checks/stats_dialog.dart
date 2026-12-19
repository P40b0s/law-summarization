import 'dart:async';
import 'package:api_client/src/bindings/signals/signals.dart';
import 'package:api_client/src/controls/checks/check_style.dart';
import 'package:api_client/src/controls/checks/period_dialog.dart';
import 'package:api_client/src/services/checks_service.dart';
import 'package:flutter/material.dart';
import 'package:intl/intl.dart';

///Статистика проверок за период (по дате публикации): доля ошибочных документов по органам и видам документов.
///Ошибочный - хотя бы одна проверка «ошибка в документе» или «сомнительно» и документ не отмечен «сверено».
///Документ считается один раз, по последней проверке. По умолчанию - текущий месяц
Future<void> showCheckStatsDialog(BuildContext context, ChecksService service) =>
  showDialog(context: context, builder: (_) => _StatsDialog(service: service));

///Документы органа: сумма по видам, виды - по убыванию доли ошибочных
class StatsGroup
{
  final String id;
  final String name;
  final List<CheckStatsRow> types;
  final int documents;
  final int problems;
  final int unchecked;
  final Map<CheckKind, int> kinds;

  StatsGroup._(this.id, this.name, this.types, this.documents, this.problems, this.unchecked, this.kinds);

  ///проверено (без не проверенных), от этого числа считается доля
  int get checked => documents - unchecked;
  double? get share => checked > 0 ? problems / checked : null;

  factory StatsGroup.of(List<CheckStatsRow> types)
  {
    final kinds = <CheckKind, int>{};
    var documents = 0, problems = 0, unchecked = 0;
    for (final t in types)
    {
      documents += t.documents;
      problems += t.problems;
      unchecked += t.unchecked;
      for (final k in t.kinds)
      {
        kinds[k.check] = (kinds[k.check] ?? 0) + k.problems;
      }
    }
    final first = types.first;
    return StatsGroup._(first.signatoryId, first.signatoryName.isEmpty ? first.signatoryId : first.signatoryName,
      types, documents, problems, unchecked, kinds);
  }
}

double? rowShare(CheckStatsRow row)
{
  final checked = row.documents - row.unchecked;
  return checked > 0 ? row.problems / checked : null;
}

///Группировка строк по органу, органы - по убыванию доли ошибочных, затем числа ошибочных
List<StatsGroup> groupStats(List<CheckStatsRow> rows)
{
  final byId = <String, List<CheckStatsRow>>{};
  for (final row in rows)
  {
    byId.putIfAbsent(row.signatoryId, () => []).add(row);
  }
  final groups = byId.values.map(StatsGroup.of).toList();
  groups.sort((a, b)
  {
    final byShare = (b.share ?? -1).compareTo(a.share ?? -1);
    return byShare != 0 ? byShare : b.problems.compareTo(a.problems);
  });
  return groups;
}

String percent(double? share) => share == null ? '—' : '${(share * 100).toStringAsFixed(share >= 0.1 || share == 0 ? 0 : 1)}%';

Color? _shareColor(double? share) => switch (share)
{
  null || 0 => null,
  >= 0.1 => Colors.red.shade700,
  >= 0.03 => Colors.orange.shade800,
  _ => Colors.amber.shade800,
};

class _StatsDialog extends StatefulWidget
{
  final ChecksService service;
  const _StatsDialog({required this.service});

  @override
  State<_StatsDialog> createState() => _StatsDialogState();
}

class _StatsDialogState extends State<_StatsDialog>
{
  final _format = DateFormat('dd.MM.yyyy');
  final List<StreamSubscription> _subs = [];
  late DateTimeRange _period;
  List<StatsGroup>? _groups;
  bool _loading = false;
  bool _onlyProblems = true;
  String _filter = '';

  @override
  void initState()
  {
    super.initState();
    final today = DateUtils.dateOnly(DateTime.now());
    _period = DateTimeRange(start: DateTime(today.year, today.month), end: today);
    _subs.add(CheckStatsResponse.rustSignalStream.listen((pack)
    {
      if (mounted) setState(() { _loading = false; _groups = groupStats(pack.message.rows); });
    }));
    //ошибку показывает общий сервис ошибок, здесь только снимается ожидание
    _subs.add(ErrorSignal.rustSignalStream.listen((_) { if (mounted && _loading) setState(() => _loading = false); }));
    _load();
  }

  @override
  void dispose()
  {
    for (final s in _subs) { s.cancel(); }
    super.dispose();
  }

  void _load()
  {
    setState(() => _loading = true);
    widget.service.stats(_period.start, _period.end);
  }

  void _setPeriod(DateTimeRange period)
  {
    _period = period;
    _load();
  }

  Future<void> _pickPeriod() async
  {
    final today = DateUtils.dateOnly(DateTime.now());
    final range = await showCheckPeriodDialog(context,
      firstDate: DateTime(today.year - 5, today.month, today.day),
      lastDate: today,
      initial: _period,
      action: 'Показать',
      actionIcon: Icons.bar_chart,
    );
    if (range != null && mounted) _setPeriod(range);
  }

  ///месяц со сдвигом от текущего, текущий - по сегодня
  void _month(int shift)
  {
    final today = DateUtils.dateOnly(DateTime.now());
    final start = DateTime(today.year, today.month + shift);
    final end = shift == 0 ? today : DateTime(start.year, start.month + 1, 0);
    _setPeriod(DateTimeRange(start: start, end: end));
  }

  @override
  Widget build(BuildContext context)
  {
    final groups = _groups;
    final visible = groups?.where((g) => (!_onlyProblems || g.problems > 0)
      && (_filter.isEmpty || g.name.toLowerCase().contains(_filter))).toList();
    final size = MediaQuery.sizeOf(context);
    return Dialog(
      insetPadding: const EdgeInsets.all(24),
      child: SizedBox(
        width: size.width.clamp(400, 1100),
        height: size.height * 0.9,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            ListTile(
              leading: const Icon(Icons.bar_chart),
              title: const Text('Статистика проверок', style: TextStyle(fontSize: 20, fontWeight: FontWeight.w500)),
              subtitle: const Text('Доля ошибочных документов (ошибка или сомнительно, не сверено) среди проверенных, по дате публикации'),
              trailing: IconButton(icon: const Icon(Icons.close), tooltip: 'Закрыть', onPressed: () => Navigator.pop(context)),
            ),
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 16),
              child: Wrap(
                spacing: 8,
                runSpacing: 8,
                crossAxisAlignment: WrapCrossAlignment.center,
                children: [
                  OutlinedButton.icon(
                    icon: const Icon(Icons.calendar_month),
                    label: Text(_period.start == _period.end
                      ? _format.format(_period.start)
                      : '${_format.format(_period.start)} — ${_format.format(_period.end)}', style: const TextStyle(fontSize: 16)),
                    onPressed: _loading ? null : _pickPeriod,
                  ),
                  TextButton(onPressed: _loading ? null : () => _month(0), child: const Text('Этот месяц')),
                  TextButton(onPressed: _loading ? null : () => _month(-1), child: const Text('Прошлый месяц')),
                  SizedBox(
                    width: 260,
                    child: TextField(
                      decoration: const InputDecoration(isDense: true, prefixIcon: Icon(Icons.search), hintText: 'Орган'),
                      onChanged: (v) => setState(() => _filter = v.trim().toLowerCase()),
                    ),
                  ),
                  FilterChip(
                    label: const Text('Только с ошибками'),
                    selected: _onlyProblems,
                    onSelected: (v) => setState(() => _onlyProblems = v),
                  ),
                ],
              ),
            ),
            if (groups != null) _Total(groups: groups),
            const Divider(height: 8),
            Expanded(
              child: _loading
                ? const Center(child: CircularProgressIndicator())
                : visible == null
                  ? const SizedBox.shrink()
                  : visible.isEmpty
                    ? Center(child: Text(groups!.isEmpty
                        ? 'За период нет проверенных документов.\nСтатистика копится с обновления сервера, по мере проверок'
                        : 'Ничего не найдено', textAlign: TextAlign.center))
                    : ListView.builder(
                        itemCount: visible.length,
                        itemBuilder: (context, i) => _GroupTile(group: visible[i]),
                      ),
            ),
          ],
        ),
      ),
    );
  }
}

class _Total extends StatelessWidget
{
  final List<StatsGroup> groups;
  const _Total({required this.groups});

  @override
  Widget build(BuildContext context)
  {
    var documents = 0, problems = 0, unchecked = 0;
    for (final g in groups)
    {
      documents += g.documents;
      problems += g.problems;
      unchecked += g.unchecked;
    }
    final checked = documents - unchecked;
    final share = checked > 0 ? problems / checked : null;
    return Padding(
      padding: const EdgeInsets.fromLTRB(16, 10, 16, 4),
      child: Text(
        'Документов: $documents, ошибочных: $problems (${percent(share)})'
        '${unchecked > 0 ? ', не проверено: $unchecked' : ''}, органов: ${groups.length}',
        style: Theme.of(context).textTheme.titleMedium,
      ),
    );
  }
}

///«Наименование 5 · Пустые страницы 2»
String kindsText(Map<CheckKind, int> kinds)
{
  final sorted = kinds.entries.where((e) => e.value > 0).toList()..sort((a, b) => b.value.compareTo(a.value));
  return sorted.map((e) => '${checkLabel(e.key)} ${e.value}').join(' · ');
}

class _Counts extends StatelessWidget
{
  final double? share;
  final int problems;
  final int checked;
  final int unchecked;
  const _Counts({required this.share, required this.problems, required this.checked, required this.unchecked});

  @override
  Widget build(BuildContext context)
  {
    return SizedBox(
      width: 170,
      child: Row(
        mainAxisAlignment: MainAxisAlignment.end,
        children: [
          Text('$problems из $checked${unchecked > 0 ? ' (+$unchecked)' : ''}', style: const TextStyle(fontSize: 14)),
          const SizedBox(width: 10),
          SizedBox(
            width: 56,
            child: Text(percent(share), textAlign: TextAlign.end,
              style: TextStyle(fontSize: 18, fontWeight: FontWeight.w600, color: _shareColor(share))),
          ),
        ],
      ),
    );
  }
}

class _GroupTile extends StatelessWidget
{
  final StatsGroup group;
  const _GroupTile({required this.group});

  @override
  Widget build(BuildContext context)
  {
    final kinds = kindsText(group.kinds);
    return ExpansionTile(
      title: Text(group.name, style: const TextStyle(fontSize: 16)),
      subtitle: kinds.isEmpty ? null : Text(kinds),
      trailing: _Counts(share: group.share, problems: group.problems, checked: group.checked, unchecked: group.unchecked),
      childrenPadding: const EdgeInsets.only(left: 24),
      children: [
        for (final t in group.types)
          ListTile(
            dense: true,
            title: Text(t.documentTypeName.isEmpty ? t.documentTypeId : t.documentTypeName, style: const TextStyle(fontSize: 15)),
            subtitle: t.kinds.isEmpty ? null : Text(kindsText({for (final k in t.kinds) k.check: k.problems})),
            trailing: _Counts(share: rowShare(t), problems: t.problems, checked: t.documents - t.unchecked, unchecked: t.unchecked),
          ),
      ],
    );
  }
}
