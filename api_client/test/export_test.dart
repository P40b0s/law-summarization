import 'dart:convert';

import 'package:api_client/src/bindings/signals/signals.dart';
import 'package:api_client/src/controls/checks/export.dart';
import 'package:api_client/src/providers/checks_provider.dart';
import 'package:flutter_test/flutter_test.dart';

CheckResult result(CheckKind check, CheckStatus status, {String? message, List<int> pages = const [], List<TitleDifference> differences = const []}) =>
  CheckResult(
    eoNumber: '0001202612010024',
    docId: 'id',
    complexName: 'Постановление Правительства Российской Федерации от 30.11.2026 № 1648\n "Об утверждении Правил"',
    pagesCount: 11,
    check: check,
    status: status,
    message: message,
    pages: pages,
    errorPages: const [],
    differences: differences,
    modelDifferences: const [],
  );

void main()
{
  test('в буфер - только проблемные результаты, со ссылкой и местом ошибки', ()
  {
    final doc = DocumentChecks(result(CheckKind.blankPages, CheckStatus.failed, message: 'Пустые страницы: 3, 5', pages: const [3, 5]))
      .add(result(CheckKind.title, CheckStatus.warning, message: 'Совпадает на 99.5%',
        differences: const [TitleDifference(card: 'статьи 20-[1] Федерального', page: 'статьи 20! []Федерального', pageRects: [])]));
    final ok = DocumentChecks(result(CheckKind.title, CheckStatus.passed));
    expect(problemsCount([doc, ok]), 2);
    final items = jsonDecode(exportProblems([doc, ok])) as List;
    expect(items, [
      {
        'url': 'http://publication.pravo.gov.ru/document/0001202612010024',
        'document': 'Постановление Правительства Российской Федерации от 30.11.2026 № 1648',
        'check': 'Пустые страницы',
        'status': 'ошибка в документе',
        'place': 'страницы 3, 5',
        'message': 'Пустые страницы: 3, 5',
      },
      {
        'url': 'http://publication.pravo.gov.ru/document/0001202612010024',
        'document': 'Постановление Правительства Российской Федерации от 30.11.2026 № 1648',
        'check': 'Наименование',
        'status': 'сомнительно',
        'place': 'в карточке «статьи 20-[1] Федерального», на странице «статьи 20! []Федерального»',
        'message': 'Совпадает на 99.5%',
      },
    ]);
    expect(exportProblems([ok]), '[]');
  });
}
