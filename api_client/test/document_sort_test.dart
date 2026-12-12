import 'package:api_client/src/bindings/signals/signals.dart';
import 'package:api_client/src/providers/document_sort.dart';
import 'package:flutter_test/flutter_test.dart';

Document doc(String eo, String complexName) => Document(
  eoNumber: eo,
  publicationDate: '2026-12-01',
  docId: eo,
  complexName: complexName,
  unloaded: false,
  pagesCount: 1,
  status: DocumentStatus.done,
  attempts: 0,
);

void main()
{
  test('орган и дата из реквизитов', ()
  {
    final r = requisitesOf('Указ Президента Российской Федерации от 11.12.2026 № 800\n "О мерах"');
    expect(r.authority, 'Президента Российской Федерации');
    expect(r.date, DateTime(2026, 12, 11));
    expect(requisitesOf('Приказ Министерства финансов Российской Федерации от 01.03.2026 № 12н').authority,
      'Министерства финансов Российской Федерации');
    expect(requisitesOf('Федеральный конституционный закон от 05.02.2026 № 1-ФКЗ').authority, 'Федеральный конституционный закон');
    expect(requisitesOf('Совместный приказ ФНС России от 05.02.2026 № 7').authority, 'ФНС России');
    final broken = requisitesOf('Документ без реквизитов');
    expect(broken.date, isNull);
  });

  final law = doc('1', 'Федеральный закон от 10.12.2026 № 400-ФЗ');
  final order = doc('2', 'Распоряжение Правительства Российской Федерации от 09.12.2026 № 3000-р');
  final decree = doc('3', 'Указ Президента Российской Федерации от 11.12.2026 № 800');
  final resolution = doc('4', 'Постановление Правительства Российской Федерации от 08.12.2026 № 2000');
  final noDate = doc('5', 'Распоряжение Президента Российской Федерации');
  final docs = [law, order, decree, resolution, noDate];
  List<String> eo(List<Document> list) => list.map((d) => d.eoNumber).toList();

  test('без сортировки - порядок сервера', ()
  {
    expect(identical(sortDocuments(docs, DocumentsSort.none, true), docs), isTrue);
  });

  test('по органу: акты одного органа вместе, внутри - по дате', ()
  {
    // правительства < президента < федеральный закон
    expect(eo(sortDocuments(docs, DocumentsSort.authority, false)), ['4', '2', '3', '5', '1']);
    expect(eo(sortDocuments(docs, DocumentsSort.authority, true)), ['1', '3', '5', '4', '2']);
  });

  test('по дате: без даты - в конце в обоих направлениях', ()
  {
    expect(eo(sortDocuments(docs, DocumentsSort.date, false)), ['4', '2', '1', '3', '5']);
    expect(eo(sortDocuments(docs, DocumentsSort.date, true)), ['3', '1', '2', '4', '5']);
  });
}
