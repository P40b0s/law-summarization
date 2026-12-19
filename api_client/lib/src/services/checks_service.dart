import 'dart:async';
import 'package:api_client/src/bindings/signals/signals.dart';
import 'package:api_client/src/providers/checks_provider.dart';
import 'package:api_client/src/services/error_service.dart';
import 'package:api_client/src/services/image_viewer_service.dart';
import 'package:intl/intl.dart';

///Вкладка «Проверки»: отчеты, запуск и отмена проверок. Изменения отчетов приходят из SSE ([CheckReportUpdated])
class ChecksService
{
  final ChecksProvider provider = ChecksProvider();
  final ErrorService _errorService;
  ///просмотр страниц документов из отчета, отдельный от вкладки суммаризации
  final ImageViewerService viewer;
  final List<StreamSubscription> _subs = [];
  final _formatter = DateFormat("yyyy-MM-dd");
  ///запрос результатов выбранного отчета уже отправлен
  bool _reportRequested = false;
  ///за время запроса отчет изменился - запросить еще раз после ответа
  bool _reportDirty = false;

  ChecksService({required this._errorService, required this.viewer})
  {
    _subs.add(CheckReportsResponse.rustSignalStream.listen((pack) => provider.setReports(pack.message.reports)));
    _subs.add(CheckReportResponse.rustSignalStream.listen((pack) => _onReport(pack.message)));
    _subs.add(CheckReportUpdated.rustSignalStream.listen((pack) => _onUpdated(pack.message.report)));
    _subs.add(CheckStarted.rustSignalStream.listen((pack) => _onStarted(pack.message.reportId)));
    _subs.add(DocumentRechecked.rustSignalStream.listen((pack) => _onRechecked(pack.message)));
    _subs.add(DocumentVerified.rustSignalStream.listen((pack) => _onVerified(pack.message)));
    _subs.add(CheckReportDeleted.rustSignalStream.listen((pack) => _onDeleted(pack.message.id)));
    refreshReports();
  }

  void refreshReports()
  {
    CheckReportsRequest().sendSignalToRust();
    final id = provider.selectedId;
    if (id != null) _requestReport(id);
  }

  ///Проверка документов, опубликованных с [from] по [to] включительно
  void run(DateTime from, DateTime to)
  {
    RunChecksRequest(from: _formatter.format(from), to: _formatter.format(to)).sendSignalToRust();
  }

  ///Статистика проверок за период, ответ - [CheckStatsResponse]
  void stats(DateTime from, DateTime to)
  {
    CheckStatsRequest(from: _formatter.format(from), to: _formatter.format(to)).sendSignalToRust();
  }

  void cancel(int id)
  {
    provider.setCancelling(id);
    CancelCheckRequest(id: id).sendSignalToRust();
  }

  ///Продолжение прерванного или отмененного отчета с места остановки
  void resume(int id) => ResumeCheckRequest(id: id).sendSignalToRust();

  ///Подбираемые параметры проверок, ответ - [CheckerSettingsResponse]
  void requestSettings() => CheckerSettingsRequest().sendSignalToRust();

  ///Сохранение параметров, ответ - [CheckerSettingsResponse] с `saved`, отказ - ошибка
  void saveSettings(CheckerSettings settings) => SaveCheckerSettingsRequest(settings: settings).sendSignalToRust();

  void settingsSaved() =>
    _errorService.spawnError('Параметры проверок сохранены, применяются со следующего документа', severity: ErrorSeverity.success);

  ///Удаление завершенного отчета, из списка он убирается по событию [CheckReportDeleted]
  void delete(int id)
  {
    DeleteCheckReportRequest(id: id).sendSignalToRust();
  }

  void _onDeleted(int id)
  {
    if (provider.selectedId == id) viewer.provider.noDocument();
    provider.remove(id);
  }

  ///отметка «сверено» отправлена с этого клиента: по ее итогу - уведомление
  final Set<String> _verifying = {};

  ///Отметка «сверено» (документ проверен, ошибкой не является) или ее снятие
  void verify(DocumentChecks doc, bool verified)
  {
    _verifying.add(doc.eoNumber);
    VerifyDocumentRequest(eoNumber: doc.eoNumber, verified: verified).sendSignalToRust();
  }

  void _onVerified(DocumentVerified message)
  {
    provider.setVerified(message.eoNumber, message.verifiedAt);
    if (_verifying.remove(message.eoNumber))
    {
      _errorService.spawnError(message.verifiedAt == null
          ? 'Документ ${message.eoNumber}: отметка «сверено» снята, он снова среди проблемных'
          : 'Документ ${message.eoNumber} сверен и убран из проблемных',
        severity: ErrorSeverity.success);
    }
    //сверенный документ пропал из списка - открывается первый видимый
    _selectVisible();
  }

  ///Повторная проверка документа выбранного отчета: заново с портала и без кэша распознавания
  void recheck(DocumentChecks doc)
  {
    final reportId = provider.selectedId;
    if (reportId == null) return;
    provider.setRechecking(reportId, doc.eoNumber, true);
    RecheckDocumentRequest(reportId: reportId, eoNumber: doc.eoNumber).sendSignalToRust();
  }

  ///сколько документов перепроверяется одновременно: каждый заново скачивается с портала и распознается
  static const _batchParallel = 3;

  ///Повторная проверка всех проблемных (не сверенных) документов выбранного отчета, по [_batchParallel] сразу.
  ///Итог - одним уведомлением в конце
  void recheckProblems()
  {
    final reportId = provider.selectedId;
    if (reportId == null || provider.batch != null) return;
    final pending = [
      for (final d in provider.problemDocuments)
        if (!provider.isRechecking(reportId, d.eoNumber)) d.eoNumber,
    ];
    if (pending.isEmpty) return;
    final batch = RecheckBatch(reportId, pending);
    provider.setBatch(batch);
    for (var i = 0; i < _batchParallel; i++)
    {
      _sendNext(batch);
    }
  }

  ///Остановка перепроверки всех: неотправленные снимаются, отправленные доделываются. Повторно (итог отправленных
  ///не пришел, например оборвалось соединение) - очередь сбрасывается сразу
  void cancelRecheckProblems()
  {
    final batch = provider.batch;
    if (batch == null) return;
    if (batch.cancelled)
    {
      for (final eoNumber in batch.running)
      {
        provider.setRechecking(batch.reportId, eoNumber, false);
      }
      batch.running.clear();
    }
    batch.pending.clear();
    batch.cancelled = true;
    if (batch.finished)
    {
      _finishBatch(batch);
    }
    else
    {
      provider.batchChanged();
    }
  }

  void _sendNext(RecheckBatch batch)
  {
    if (batch.pending.isEmpty) return;
    final eoNumber = batch.pending.removeAt(0);
    batch.running.add(eoNumber);
    provider.setRechecking(batch.reportId, eoNumber, true);
    RecheckDocumentRequest(reportId: batch.reportId, eoNumber: eoNumber).sendSignalToRust();
  }

  void _finishBatch(RecheckBatch batch)
  {
    provider.setBatch(null);
    final remained = batch.done - batch.fixed - batch.errors;
    _errorService.spawnError(
      '${batch.cancelled ? 'Перепроверка остановлена' : 'Перепроверка завершена'}: документов ${batch.done} из ${batch.total}, '
        'стали валидными ${batch.fixed}, проблемы остались у $remained${batch.errors > 0 ? ', ошибок ${batch.errors}' : ''}',
      severity: batch.errors > 0 ? ErrorSeverity.warning : ErrorSeverity.success);
  }

  void _onRechecked(DocumentRechecked result)
  {
    provider.setRechecking(result.reportId, result.eoNumber, false);
    final batch = provider.batch;
    if (batch != null && batch.reportId == result.reportId && batch.running.remove(result.eoNumber))
    {
      batch.done++;
      if (result.error != null)
      {
        batch.errors++;
      }
      else if (result.valid)
      {
        batch.fixed++;
      }
      _sendNext(batch);
      if (batch.finished)
      {
        _finishBatch(batch);
      }
      else
      {
        provider.batchChanged();
      }
      if (result.error == null && result.reportId == provider.selectedId) _requestReport(result.reportId);
      return;
    }
    final error = result.error;
    if (error != null)
    {
      _errorService.spawnError('Не удалось повторно проверить документ ${result.eoNumber}: $error');
    }
    else if (result.valid)
    {
      _errorService.spawnError('Документ ${result.eoNumber} теперь валиден: ${result.complexName}', severity: ErrorSeverity.success);
    }
    else
    {
      _errorService.spawnError('Документ ${result.eoNumber} проверен повторно, проблемы остались', severity: ErrorSeverity.warning);
    }
    if (error == null && result.reportId == provider.selectedId) _requestReport(result.reportId);
  }

  void selectReport(int id)
  {
    if (provider.selectedId != id) viewer.provider.noDocument();
    provider.select(id);
    _requestReport(id);
  }

  ///Документ из отчета в просмотрщике: первая проблемная страница
  void selectDocument(DocumentChecks doc)
  {
    openPage(doc, doc.firstProblemPage);
  }

  ///Страница документа из отчета
  void openPage(DocumentChecks doc, int page)
  {
    provider.selectDocument(doc.eoNumber);
    viewer.openDocument(doc.docId, doc.pagesCount, page, marks: {1: doc.titleMarks});
  }

  ///Фильтр «только проблемные»: если открытый документ скрыт, открывается первый видимый
  void setOnlyProblems(bool value)
  {
    provider.setOnlyProblems(value);
    _selectVisible();
  }

  ///открытый документ пропал из списка или еще не выбран - открывается первый видимый
  void _selectVisible()
  {
    final documents = provider.visibleDocuments;
    final selected = provider.selectedDocument;
    if (documents.isEmpty || documents.any((d) => d.eoNumber == selected)) return;
    selectDocument(documents.first);
  }

  void _requestReport(int id)
  {
    if (_reportRequested)
    {
      _reportDirty = true;
      return;
    }
    _reportRequested = true;
    CheckReportRequest(id: id).sendSignalToRust();
  }

  void _onReport(CheckReportResponse response)
  {
    _reportRequested = false;
    provider.setResults(response.report, response.results);
    if (provider.resultsLoaded) _selectVisible();
    final id = provider.selectedId;
    //выбран другой отчет или выбранный изменился, пока шел запрос
    if (id != null && (_reportDirty || id != response.report.id))
    {
      _reportDirty = false;
      _requestReport(id);
    }
  }

  void _onUpdated(CheckReport report)
  {
    final previous = provider.upsert(report);
    if (report.id != provider.selectedId) return;
    //результаты меняются только когда проверен очередной документ или отчет завершен
    if (previous == null || previous.processed != report.processed || previous.status != report.status)
    {
      _requestReport(report.id);
    }
  }

  void _onStarted(int id)
  {
    _errorService.spawnError('Проверка поставлена в очередь, отчет № $id', severity: ErrorSeverity.success);
    selectReport(id);
  }

  Future<void> dispose() async
  {
    for (final sub in _subs)
    {
      await sub.cancel();
    }
    provider.dispose();
  }
}
