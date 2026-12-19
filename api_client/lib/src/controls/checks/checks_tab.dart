import 'package:api_client/src/bindings/signals/signals.dart';
import 'package:api_client/src/controls/checks/check_style.dart';
import 'package:api_client/src/controls/checks/period_dialog.dart';
import 'package:api_client/src/controls/checks/stats_dialog.dart';
import 'package:api_client/src/controls/checks/report_view.dart';
import 'package:api_client/src/controls/signatories_dialog.dart';
import 'package:api_client/src/controls/image_viewer.dart';
import 'package:api_client/src/providers/checks_provider.dart';
import 'package:api_client/src/services.dart';
import 'package:api_client/src/services/checks_service.dart';
import 'package:flutter/material.dart';

///Вкладка «Проверки»: отчеты, результаты выбранного отчета, страница документа
class ChecksTab extends StatefulWidget
{
  const ChecksTab({super.key});
  @override
  State<ChecksTab> createState() => _ChecksTabState();
}

class _ChecksTabState extends State<ChecksTab>
{
  @override
  void initState()
  {
    super.initState();
    // запрос из конструктора сервиса уходит до запуска Rust и может потеряться
    context.appServices.checksService.refreshReports();
  }

  @override
  Widget build(BuildContext context)
  {
    return Padding(
      padding: const EdgeInsets.all(30),
      child: Row(
        children: [
          const SizedBox(width: 420, child: ReportsPanel()),
          const Expanded(child: ReportView()),
          SizedBox(width: 600, child: _DocumentPages(service: context.appServices.checksService)),
        ],
      ),
    );
  }
}

///Страницы документа, выбранного в отчете
class _DocumentPages extends StatelessWidget
{
  final ChecksService service;
  const _DocumentPages({required this.service});

  @override
  Widget build(BuildContext context)
  {
    return ListenableBuilder(
      listenable: service.viewer.provider,
      builder: (context, child) => service.viewer.provider.docId.isEmpty
        ? const Center(child: Text('Выберите документ в отчете', style: TextStyle(fontSize: 16)))
        : child!,
      child: ImageViewer(service: service.viewer),
    );
  }
}

class ReportsPanel extends StatelessWidget
{
  const ReportsPanel({super.key});

  Future<void> _run(BuildContext context) async
  {
    final today = DateUtils.dateOnly(DateTime.now());
    final yesterday = today.subtract(const Duration(days: 1));
    final range = await showCheckPeriodDialog(
      context,
      //глубина выбора - 5 лет, длину периода ограничивает сервер (checker.max_period_days)
      firstDate: DateTime(today.year - 5, today.month, today.day),
      lastDate: today,
      initial: DateTimeRange(start: yesterday, end: yesterday),
    );
    if (range != null && context.mounted)
    {
      context.appServices.checksService.run(range.start, range.end);
    }
  }

  @override
  Widget build(BuildContext context)
  {
    final service = context.appServices.checksService;
    return Card(
      margin: const EdgeInsets.all(8),
      elevation: 2,
      child: Column(
        children: [
          const ListTile(
            leading: Icon(Icons.fact_check),
            title: Text('Отчеты проверок', style: TextStyle(fontSize: 19, fontWeight: FontWeight.w500)),
          ),
          //отчеты обновляются из SSE, после переподключения список перечитывается сам
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 0, 16, 8),
            child: Wrap(
              spacing: 4,
              runSpacing: 4,
              crossAxisAlignment: WrapCrossAlignment.center,
              children: [
                FilledButton.icon(
                  icon: const Icon(Icons.play_arrow),
                  label: const Text('Проверить период'),
                  onPressed: () => _run(context),
                ),
                TextButton.icon(
                  icon: const Icon(Icons.bar_chart),
                  label: const Text('Статистика'),
                  onPressed: () => showCheckStatsDialog(context, service),
                ),
                TextButton.icon(
                  icon: const Icon(Icons.account_balance),
                  label: const Text('Подписанты'),
                  onPressed: () => showSignatoriesDialog(context, checks: true),
                ),
              ],
            ),
          ),
          Divider(color: Theme.of(context).colorScheme.primary, thickness: 2, indent: 20, endIndent: 20, height: 4),
          Expanded(
            child: ListenableBuilder(
              listenable: service.provider,
              builder: (context, _)
              {
                final provider = service.provider;
                if (provider.reports.isEmpty)
                {
                  return const Center(child: Text('Отчетов пока нет'));
                }
                return ListView.builder(
                  itemCount: provider.reports.length,
                  padding: const EdgeInsets.all(3),
                  itemBuilder: (context, index) => _ReportTile(report: provider.reports[index]),
                );
              },
            ),
          ),
        ],
      ),
    );
  }
}

class _ReportTile extends StatelessWidget
{
  final CheckReport report;
  const _ReportTile({required this.report});

  Future<void> _confirmDelete(BuildContext context) async
  {
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Удалить отчет?'),
        content: Text('Отчет проверки за ${reportPeriod(report)} будет удален вместе с результатами.'
          '${report.trigger == ReportTrigger.schedule ? '\nПроверка по расписанию за этот день будет выполнена заново при следующем запуске расписания.' : ''}'),
        actions: [
          TextButton(onPressed: () => Navigator.pop(context, false), child: const Text('Отмена')),
          FilledButton(onPressed: () => Navigator.pop(context, true), child: const Text('Удалить')),
        ],
      ),
    );
    if (confirmed == true && context.mounted) context.appServices.checksService.delete(report.id);
  }

  @override
  Widget build(BuildContext context)
  {
    final service = context.appServices.checksService;
    final provider = service.provider;
    final scheme = Theme.of(context).colorScheme;
    final selected = provider.selectedId == report.id;
    final active = isActive(report.status);
    return Material(
      elevation: selected ? 4 : 1,
      color: selected ? scheme.secondaryContainer : scheme.surfaceContainerLow,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(8),
        side: selected ? BorderSide(color: scheme.primary, width: 3) : BorderSide(color: scheme.outlineVariant, width: 1),
      ),
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onTap: () => service.selectReport(report.id),
        child: Column(
          children: [
            ListTile(
              key: ValueKey(report.id),
              leading: reportStatusIcon(report),
              title: Text(reportPeriod(report), style: const TextStyle(fontSize: 17)),
              subtitle: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text('${reportStatusLabel(report.status)}, ${triggerLabel(report.trigger)}', style: const TextStyle(fontSize: 15)),
                  const SizedBox(height: 6),
                  ReportStats(report: report, compact: true),
                ],
              ),
              isThreeLine: true,
              trailing: active
                ? IconButton(
                    tooltip: 'Отменить проверку',
                    icon: const Icon(Icons.stop_circle_outlined),
                    onPressed: provider.isCancelling(report.id) ? null : () => service.cancel(report.id),
                  )
                : Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      //прерванный или отмененный продолжается с места остановки
                      if (report.status == ReportStatus.failed || report.status == ReportStatus.cancelled)
                        IconButton(
                          tooltip: 'Продолжить проверку: проверенные документы пропускаются',
                          icon: const Icon(Icons.play_circle_outline),
                          onPressed: () => service.resume(report.id),
                        ),
                      IconButton(
                        tooltip: 'Удалить отчет',
                        icon: const Icon(Icons.delete_outline),
                        onPressed: () => _confirmDelete(context),
                      ),
                    ],
                  ),
            ),
            if (report.status == ReportStatus.running)
              ReportProgress(report: report),
          ],
        ),
      ),
    );
  }
}
