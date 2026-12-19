import 'package:api_client/src/bindings/signals/signals.dart';
import 'package:api_client/src/controls/checks/stats_dialog.dart';
import 'package:flutter_test/flutter_test.dart';

CheckStatsRow row(String signatory, String type, int documents, int problems, {int unchecked = 0, List<CheckKindCount> kinds = const []}) =>
  CheckStatsRow(signatoryId: signatory, signatoryName: signatory == 'a' ? 'Орган А' : '', documentTypeId: type, documentTypeName: '',
    documents: documents, problems: problems, unchecked: unchecked, kinds: kinds);

void main()
{
  test('органы суммируют виды, сортировка по доле, не проверенные не входят в долю', ()
  {
    final groups = groupStats([
      row('a', 't1', 10, 1, kinds: [CheckKindCount(check: CheckKind.title, problems: 1)]),
      row('b', 't1', 4, 2, unchecked: 2, kinds: [CheckKindCount(check: CheckKind.pages, problems: 2)]),
      row('a', 't2', 10, 1, kinds: [CheckKindCount(check: CheckKind.title, problems: 1)]),
      row('c', 't1', 0, 0, unchecked: 3),
    ]);
    expect(groups.map((g) => g.id), ['b', 'a', 'c']);
    final b = groups[0];
    expect((b.documents, b.checked, b.problems, b.share), (4, 2, 2, 1.0));
    expect(b.name, 'b', reason: 'нет в справочнике - id');
    final a = groups[1];
    expect((a.name, a.documents, a.problems, a.kinds[CheckKind.title]), ('Орган А', 20, 2, 2));
    expect(percent(a.share), '10%');
    expect(percent(groups[2].share), '—');
    expect(percent(0.034), '3.4%');
    expect(kindsText(a.kinds), 'Наименование 2');
  });
}
