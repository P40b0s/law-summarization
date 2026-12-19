import 'package:api_client/src/bindings/signals/signals.dart';
import 'package:api_client/src/controls/checks/check_style.dart';
import 'package:api_client/src/controls/checks/export.dart';
import 'package:api_client/src/providers/checks_provider.dart';
import 'package:api_client/src/services.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

///Результаты выбранного отчета по документам
class ReportView extends StatelessWidget
{
  const ReportView({super.key});

  @override
  Widget build(BuildContext context)
  {
    final service = context.appServices.checksService;
    return ListenableBuilder(
      listenable: service.provider,
      builder: (context, _)
      {
        final provider = service.provider;
        final report = provider.selected;
        if (report == null)
        {
          return const Center(child: Text('Выберите отчет или запустите проверку'));
        }
        final documents = provider.visibleDocuments;
        return Card(
          margin: const EdgeInsets.all(8),
          elevation: 2,
          child: Column(
            children: [
              _header(context, report, provider),
              //у выполняемой проверки шапку отделяет прогресс
              if (report.status != ReportStatus.running)
                Divider(color: Theme.of(context).colorScheme.primary, thickness: 2, indent: 20, endIndent: 20, height: 4),
              Expanded(
                child: !provider.resultsLoaded
                  ? const Center(child: CircularProgressIndicator())
                  : documents.isEmpty
                    ? Center(child: Text(provider.onlyProblems && provider.documentsCount > 0
                        ? 'Проблем не найдено'
                        : isActive(report.status) ? 'Документы еще проверяются' : 'Документов нет'))
                    : ListView.builder(
                        itemCount: documents.length,
                        padding: const EdgeInsets.all(3),
                        itemBuilder: (context, index) => _DocumentCard(doc: documents[index]),
                      ),
              ),
            ],
          ),
        );
      },
    );
  }

  Widget _header(BuildContext context, CheckReport report, ChecksProvider provider)
  {
    final service = context.appServices.checksService;
    final finished = report.finishedAt;
    final started = 'Запущена ${formatDateTime(report.createdAt)}${finished == null ? '' : ', завершена ${formatDateTime(finished)}'}';
    return Column(
      children: [
        ListTile(
          leading: reportStatusIcon(report),
          title: Text('Проверка документов за ${reportPeriod(report)}', style: const TextStyle(fontSize: 19, fontWeight: FontWeight.w500)),
          subtitle: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text('${reportStatusLabel(report.status)}, ${triggerLabel(report.trigger)}. $started', style: const TextStyle(fontSize: 15)),
              const SizedBox(height: 8),
              ReportStats(report: report),
            ],
          ),
          isThreeLine: true,
          trailing: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              _recheckProblemsButton(context, report, provider),
              _copyProblemsButton(context, provider),
              const SizedBox(width: 8),
              const Text('Только проблемные', style: TextStyle(fontSize: 15)),
              Switch(value: provider.onlyProblems, onChanged: service.setOnlyProblems),
            ],
          ),
        ),
        if (report.error != null)
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 4),
            child: Text(report.error!, style: const TextStyle(color: Colors.red, fontSize: 15)),
          ),
        if (report.status == ReportStatus.running)
          ReportProgress(report: report),
      ],
    );
  }
}

///Перепроверка всех проблемных документов отчета; идет - прогресс и остановка
Widget _recheckProblemsButton(BuildContext context, CheckReport report, ChecksProvider provider)
{
  final service = context.appServices.checksService;
  final batch = provider.batch;
  if (batch != null)
  {
    if (batch.reportId != report.id)
    {
      return const IconButton(tooltip: 'Идет перепроверка другого отчета', icon: Icon(Icons.replay_circle_filled), onPressed: null);
    }
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        const SizedBox(width: 18, height: 18, child: CircularProgressIndicator(strokeWidth: 2)),
        const SizedBox(width: 8),
        Text(batch.cancelled ? 'Останавливается: ${batch.done}/${batch.total}' : 'Перепроверка: ${batch.done}/${batch.total}',
          style: const TextStyle(fontSize: 15)),
        IconButton(
          tooltip: batch.cancelled
            ? 'Сбросить сразу, не дожидаясь начатых документов'
            : 'Остановить: неотправленные документы не перепроверяются, начатые доделываются',
          icon: const Icon(Icons.stop_circle_outlined),
          onPressed: service.cancelRecheckProblems,
        ),
      ],
    );
  }
  final count = provider.resultsLoaded ? provider.problemDocuments.length : 0;
  final active = isActive(report.status);
  return IconButton(
    tooltip: active
      ? 'Проверка еще идет'
      : count == 0
        ? 'Нет проблемных документов'
        : 'Проверить повторно все проблемные документы ($count): заново с портала, страницы распознаются заново',
    icon: const Icon(Icons.replay_circle_filled),
    onPressed: active || count == 0 ? null : service.recheckProblems,
  );
}

///Проблемные документы списка (с учетом фильтра) в буфер обмена текстом: наименование, номер опубликования, ошибки
Widget _copyProblemsButton(BuildContext context, ChecksProvider provider)
{
  final documents = provider.visibleDocuments;
  final count = provider.resultsLoaded ? problemsCount(documents) : 0;
  return IconButton(
    tooltip: count == 0
      ? 'Нет ошибок для копирования'
      : 'Скопировать ошибки ($count) в буфер обмена: наименование, номер опубликования, ошибка',
    icon: const Icon(Icons.copy_all_outlined),
    onPressed: count == 0 ? null : () async
    {
      final errors = context.appServices.errorService;
      await Clipboard.setData(ClipboardData(text: exportProblems(documents)));
      errors.spawnError('Скопировано ошибок: $count', severity: ErrorSeverity.success);
    },
  );
}

class _DocumentCard extends StatelessWidget
{
  final DocumentChecks doc;
  const _DocumentCard({required this.doc});

  Widget _recheckButton(BuildContext context)
  {
    final service = context.appServices.checksService;
    final reportId = service.provider.selectedId;
    if (reportId != null && service.provider.isRechecking(reportId, doc.eoNumber))
    {
      return const Padding(
        padding: EdgeInsets.all(8),
        child: SizedBox(width: 20, height: 20, child: CircularProgressIndicator(strokeWidth: 2)),
      );
    }
    return IconButton(
      tooltip: 'Проверить повторно: документ заново берется с портала, страницы распознаются заново',
      icon: const Icon(Icons.replay),
      onPressed: () => service.recheck(doc),
    );
  }

  ///«Сверено»: документ проверен оператором, ошибкой не является - пропадает из проблемных. Повторное
  ///нажатие (при выключенном фильтре) снимает отметку
  Widget _verifyButton(BuildContext context)
  {
    final service = context.appServices.checksService;
    final verifiedAt = doc.verifiedAt;
    return IconButton(
      visualDensity: VisualDensity.compact,
      tooltip: verifiedAt == null
        ? 'Сверено: документ проверен, ошибкой не является - убрать из проблемных'
        : 'Сверено ${formatDateTime(verifiedAt)}: документ проверен, ошибкой не является. Нажмите, чтобы снять отметку и вернуть в проблемные',
      icon: verifiedAt == null
        ? const Icon(Icons.verified_outlined)
        : Icon(Icons.verified, color: Colors.green.shade700),
      onPressed: () => service.verify(doc, verifiedAt == null),
    );
  }

  @override
  Widget build(BuildContext context)
  {
    final scheme = Theme.of(context).colorScheme;
    final service = context.appServices.checksService;
    final selected = service.provider.selectedDocument == doc.eoNumber;
    return Card(
      elevation: selected ? 3 : 1,
      color: selected ? scheme.secondaryContainer : scheme.surfaceContainerLow,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(12),
        side: selected ? BorderSide(color: scheme.primary, width: 2) : BorderSide.none,
      ),
      clipBehavior: Clip.antiAlias,
      margin: const EdgeInsets.symmetric(vertical: 3),
      child: InkWell(
        //страницы документа открываются в просмотрщике справа
        onTap: () => service.selectDocument(doc),
        child: Padding(
        padding: const EdgeInsets.all(12),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      //полностью: наименование сверяется с отличиями ниже, отличия выделены прямо в нем
                      Text.rich(highlightSpans(
                        doc.complexName,
                        [
                          for (final result in doc.results)
                            for (final d in result.differences)
                              if (d.cardSpan != null) d.cardSpan!,
                        ],
                        TextStyle(fontSize: 17, fontWeight: FontWeight.w500, color: scheme.onSurface),
                        differenceStyle(),
                      )),
                      Text('${doc.eoNumber}, страниц: ${doc.pagesCount}', style: TextStyle(color: scheme.onSurfaceVariant, fontSize: 14)),
                    ],
                  ),
                ),
                if (doc.hasProblem) _recheckButton(context),
              ],
            ),
            const SizedBox(height: 6),
            for (final result in doc.results) _ResultRow(doc: doc, result: result),
            if (doc.hasProblem) Align(alignment: Alignment.centerRight, child: _verifyButton(context)),
          ],
        ),
        ),
      ),
    );
  }
}

class _ResultRow extends StatelessWidget
{
  final DocumentChecks doc;
  final CheckResult result;
  const _ResultRow({required this.doc, required this.result});

  ///второе мнение модели по изображению страницы
  Widget _modelVerdict(CheckResult result, TextStyle base)
  {
    final error = result.modelError;
    if (result.modelMatches == null && error != null)
    {
      return Padding(
        padding: const EdgeInsets.only(top: 2, bottom: 2),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            const Icon(Icons.smart_toy_outlined, size: 20, color: Colors.orange),
            const SizedBox(width: 4),
            Expanded(child: Text('Мнение модели не получено: $error', style: base.copyWith(fontStyle: FontStyle.italic))),
          ],
        ),
      );
    }
    final matches = result.modelMatches == true;
    return Padding(
      padding: const EdgeInsets.only(top: 2, bottom: 2),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Icon(Icons.smart_toy_outlined, size: 20, color: matches ? Colors.green : Colors.red),
          const SizedBox(width: 4),
          Expanded(
            child: Text(
              [
                matches
                  ? 'Модель: совпадает, отличия ниже - ошибки распознавания'
                  : 'Модель: не совпадает',
                for (final d in result.modelDifferences) 'в карточке «${d.card}», на странице «${d.page}»',
              ].join('\n'),
              style: base.copyWith(fontStyle: FontStyle.italic),
            ),
          ),
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context)
  {
    final service = context.appServices.checksService;
    final scheme = Theme.of(context).colorScheme;
    final base = TextStyle(color: scheme.onSurface, fontSize: 15);
    final highlight = differenceStyle();
    final similarity = result.titleSimilarity;
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 3),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          checkStatusIcon(result.status),
          const SizedBox(width: 8),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  similarity == null ? checkLabel(result.check) : '${checkLabel(result.check)}: совпадение ${similarityPercent(similarity)}',
                  style: TextStyle(fontSize: 16, fontWeight: FontWeight.w500, color: checkStatusColor(result.status)),
                ),
                //отличия наименования показываются отдельно, в сообщении они дублируются
                if (result.message != null && result.differences.isEmpty && result.modelMatches == null && result.modelError == null) Text(result.message!, style: base),
                if (result.modelMatches != null || result.modelError != null) _modelVerdict(result, base),
                for (final d in result.differences)
                  Padding(
                    padding: const EdgeInsets.only(top: 2),
                    child: Text.rich(TextSpan(style: base, children: [
                      const TextSpan(text: 'в карточке: '),
                      highlightDifference(d.card, base, highlight),
                      const TextSpan(text: '\nна странице: '),
                      highlightDifference(d.page, base, highlight),
                    ])),
                  ),
                if (isProblem(result.status) && (result.pages.isNotEmpty || result.errorPages.isNotEmpty || result.palePages.isNotEmpty))
                  Wrap(
                    spacing: 4,
                    runSpacing: 4,
                    children: [
                      for (final page in result.pages)
                        result.check == CheckKind.pages
                          ? Tooltip(
                              message: 'Повернутая страница: текст лежит боком или вверх ногами',
                              child: ActionChip(
                                avatar: const Icon(Icons.screen_rotation_alt, size: 16, color: Colors.orange),
                                label: Text('стр. $page', style: const TextStyle(fontSize: 15)),
                                onPressed: () => service.openPage(doc, page),
                              ),
                            )
                          : ActionChip(
                              avatar: const Icon(Icons.description_outlined, size: 16),
                              label: Text('стр. $page', style: const TextStyle(fontSize: 15)),
                              onPressed: () => service.openPage(doc, page),
                            ),
                      for (final page in result.palePages)
                        Tooltip(
                          message: 'Бледная страница: плохое качество скана',
                          child: ActionChip(
                            avatar: const Icon(Icons.contrast, size: 16, color: Colors.orange),
                            label: Text('стр. $page', style: const TextStyle(fontSize: 15)),
                            onPressed: () => service.openPage(doc, page),
                          ),
                        ),
                      for (final page in result.errorPages)
                        Tooltip(
                          message: 'Страницу не удалось скачать или прочитать',
                          child: ActionChip(
                            avatar: const Icon(Icons.broken_image_outlined, size: 16, color: Colors.purple),
                            label: Text('стр. $page', style: const TextStyle(fontSize: 15)),
                            onPressed: () => service.openPage(doc, page),
                          ),
                        ),
                    ],
                  ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}
