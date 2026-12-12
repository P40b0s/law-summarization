import 'package:api_client/src/bindings/signals/signals.dart';
import 'package:api_client/src/controls/checks/export.dart';
import 'package:api_client/src/providers/checks_provider.dart';
import 'package:flutter_test/flutter_test.dart';

CheckResult result(String eo, CheckStatus status, {String? verifiedAt}) =>
  CheckResult(
    eoNumber: eo,
    docId: 'id$eo',
    complexName: 'Приказ $eo',
    pagesCount: 2,
    check: CheckKind.title,
    status: status,
    message: 'Совпадает на 95.4%',
    pages: const [1],
    errorPages: const [],
    palePages: const [],
    differences: const [],
    modelDifferences: const [],
    verifiedAt: verifiedAt,
  );

CheckReport report({int problems = 2, int verified = 0}) => CheckReport(
  id: 1,
  createdAt: '2026-11-28T20:23:00',
  dateFrom: '2026-11-23',
  dateTo: '2026-11-23',
  trigger: ReportTrigger.schedule,
  status: ReportStatus.done,
  documents: 3,
  processed: 3,
  problems: problems,
  pages: 6,
  pagesProcessed: 6,
  verified: verified,
);

void main()
{
  test('сверенный документ пропадает из проблемных, в буфер не копируется', ()
  {
    final provider = ChecksProvider()..select(1);
    provider.setResults(report(verified: 1), [
      result('1', CheckStatus.warning, verifiedAt: '2026-12-03T10:00:00'),
      result('2', CheckStatus.failed),
      result('3', CheckStatus.passed),
    ]);
    expect(provider.visibleDocuments.map((d) => d.eoNumber), ['2']);
    expect(openProblems(provider.selected!), 1);

    //отметку сняли (с любого клиента) - снова среди проблемных
    provider.setVerified('1', null);
    expect(provider.visibleDocuments.map((d) => d.eoNumber), ['1', '2']);
    expect(problemsCount(provider.visibleDocuments), 2);

    provider.setVerified('2', '2026-12-03T10:05:00');
    expect(provider.visibleDocuments.map((d) => d.eoNumber), ['1']);
    //без фильтра видны все, сверенные в буфер не идут
    provider.setOnlyProblems(false);
    expect(provider.visibleDocuments.length, 3);
    expect(problemsCount(provider.visibleDocuments), 1);
    expect(exportProblems(provider.visibleDocuments), contains('Приказ 1'));
    expect(exportProblems(provider.visibleDocuments), isNot(contains('Приказ 2')));
  });

  test('сверенных больше проблем (старые данные) - не меньше нуля', ()
  {
    expect(openProblems(report(problems: 1, verified: 2)), 0);
  });
}
