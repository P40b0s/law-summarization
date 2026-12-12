import 'package:api_client/src/bindings/signals/signals.dart';
import 'package:flutter/material.dart';

///Проверка требует внимания оператора
bool isProblem(CheckStatus status) =>
  status == CheckStatus.warning || status == CheckStatus.failed || status == CheckStatus.error;

///Проблемных документов отчета, не сверенных оператором
int openProblems(CheckReport report) => report.problems > report.verified ? report.problems - report.verified : 0;

///Отчет еще выполняется или ждет очереди
bool isActive(ReportStatus status) => status == ReportStatus.queued || status == ReportStatus.running;

///Результаты всех проверок одного документа
class DocumentChecks
{
  final String eoNumber;
  final String docId;
  final String complexName;
  final int pagesCount;
  final List<CheckResult> results;
  final bool hasProblem;
  ///когда оператор отметил «сверено»: проверен, ошибкой не является (отметка общая для всех отчетов)
  String? verifiedAt;
  DocumentChecks(CheckResult first)
    : eoNumber = first.eoNumber,
      docId = first.docId,
      complexName = first.complexName,
      pagesCount = first.pagesCount,
      results = [first],
      hasProblem = isProblem(first.status),
      verifiedAt = first.verifiedAt;
  DocumentChecks._(this.eoNumber, this.docId, this.complexName, this.pagesCount, this.results, this.hasProblem, this.verifiedAt);
  ///есть проблемы и оператор их еще не сверил
  bool get needsAttention => hasProblem && verifiedAt == null;
  ///места отличий наименования на первой странице (доли страницы)
  List<Rect> get titleMarks => [
    for (final r in results)
      for (final d in r.differences)
        for (final p in d.pageRects) Rect.fromLTRB(p.left, p.top, p.right, p.bottom),
  ];
  ///первая проблемная страница (для пустых страниц - первая пустая или нечитаемая), иначе первая
  int get firstProblemPage
  {
    for (final r in results)
    {
      if (!isProblem(r.status)) continue;
      if (r.pages.isNotEmpty) return r.pages.first;
      if (r.errorPages.isNotEmpty) return r.errorPages.first;
      if (r.palePages.isNotEmpty) return r.palePages.first;
    }
    return 1;
  }
  DocumentChecks add(CheckResult result) =>
    DocumentChecks._(eoNumber, docId, complexName, pagesCount, results..add(result), hasProblem || isProblem(result.status), verifiedAt);
}

///Перепроверка всех проблемных документов отчета: очередь, отправляется по несколько
class RecheckBatch
{
  final int reportId;
  final int total;
  ///еще не отправлены
  final List<String> pending;
  ///отправлены, итога нет
  final Set<String> running = {};
  int done = 0;
  ///стали валидными
  int fixed = 0;
  ///перепроверка не удалась
  int errors = 0;
  bool cancelled = false;
  RecheckBatch(this.reportId, this.pending) : total = pending.length;
  bool get finished => pending.isEmpty && running.isEmpty;
}

class ChecksProvider extends ChangeNotifier
{
  List<CheckReport> _reports = [];
  ///новые сверху
  List<CheckReport> get reports => _reports;
  int? _selectedId;
  int? get selectedId => _selectedId;
  CheckReport? get selected
  {
    for (final r in _reports)
    {
      if (r.id == _selectedId) return r;
    }
    return null;
  }
  ///результаты выбранного отчета по документам
  List<DocumentChecks> _documents = [];
  int? _documentsReportId;
  bool get resultsLoaded => _documentsReportId != null && _documentsReportId == _selectedId;
  bool _onlyProblems = true;
  bool get onlyProblems => _onlyProblems;
  ///«только проблемные» - без сверенных оператором
  List<DocumentChecks> get visibleDocuments => _onlyProblems ? _documents.where((d) => d.needsAttention).toList() : _documents;
  int get documentsCount => _documents.length;
  ///проблемные документы отчета, не сверенные оператором (без учета фильтра)
  List<DocumentChecks> get problemDocuments => _documents.where((d) => d.needsAttention).toList();
  RecheckBatch? _batch;
  ///идет перепроверка всех проблемных
  RecheckBatch? get batch => _batch;
  void setBatch(RecheckBatch? batch)
  {
    _batch = batch;
    notifyListeners();
  }
  ///прогресс перепроверки изменился
  void batchChanged() => notifyListeners();
  final Set<String> _rechecking = {};
  ///документ отчета проверяется повторно
  bool isRechecking(int reportId, String eoNumber) => _rechecking.contains('$reportId/$eoNumber');
  void setRechecking(int reportId, String eoNumber, bool value)
  {
    final key = '$reportId/$eoNumber';
    final changed = value ? _rechecking.add(key) : _rechecking.remove(key);
    if (changed) notifyListeners();
  }
  final Set<int> _cancelling = {};
  ///отмена отправлена, ждем итоговый статус
  bool isCancelling(int id) => _cancelling.contains(id);

  void setReports(List<CheckReport> reports)
  {
    _reports = reports;
    _cancelling.removeWhere((id) => !reports.any((r) => r.id == id && isActive(r.status)));
    notifyListeners();
  }

  ///Новый или измененный отчет, возвращает предыдущее состояние
  CheckReport? upsert(CheckReport report)
  {
    final i = _reports.indexWhere((r) => r.id == report.id);
    final previous = i == -1 ? null : _reports[i];
    _reports = i == -1 ? [report, ..._reports] : ([..._reports]..[i] = report);
    if (!isActive(report.status)) _cancelling.remove(report.id);
    notifyListeners();
    return previous;
  }

  ///Отчет удален: убирается из списка, выбор и результаты сбрасываются
  void remove(int id)
  {
    final before = _reports.length;
    _reports = _reports.where((r) => r.id != id).toList();
    if (_selectedId == id)
    {
      _selectedId = null;
      _selectedDocument = null;
      _documents = [];
      _documentsReportId = null;
    }
    _rechecking.removeWhere((key) => key.startsWith('$id/'));
    if (_batch?.reportId == id) _batch = null;
    if (before != _reports.length || _selectedId == null) notifyListeners();
  }

  void select(int id)
  {
    if (_selectedId == id) return;
    _selectedId = id;
    _selectedDocument = null;
    notifyListeners();
  }

  String? _selectedDocument;
  ///документ, открытый в просмотрщике страниц
  String? get selectedDocument => _selectedDocument;
  void selectDocument(String eoNumber)
  {
    if (_selectedDocument == eoNumber) return;
    _selectedDocument = eoNumber;
    notifyListeners();
  }

  void setResults(CheckReport report, List<CheckResult> results)
  {
    if (report.id != _selectedId) return;
    final byDocument = <String, DocumentChecks>{};
    for (final result in results)
    {
      final doc = byDocument[result.eoNumber];
      byDocument[result.eoNumber] = doc == null ? DocumentChecks(result) : doc.add(result);
    }
    _documents = byDocument.values.toList();
    _documentsReportId = report.id;
    upsert(report);
  }

  void setOnlyProblems(bool value)
  {
    _onlyProblems = value;
    notifyListeners();
  }

  ///Отметка «сверено» документа поставлена или снята (в любом отчете - она общая)
  void setVerified(String eoNumber, String? verifiedAt)
  {
    var changed = false;
    for (final doc in _documents)
    {
      if (doc.eoNumber == eoNumber && doc.verifiedAt != verifiedAt)
      {
        doc.verifiedAt = verifiedAt;
        changed = true;
      }
    }
    if (changed) notifyListeners();
  }

  void setCancelling(int id)
  {
    if (_cancelling.add(id)) notifyListeners();
  }
}
