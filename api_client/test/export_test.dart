import 'package:api_client/src/bindings/signals/signals.dart';
import 'package:api_client/src/controls/checks/export.dart';
import 'package:api_client/src/controls/checks/check_style.dart';
import 'package:api_client/src/providers/checks_provider.dart';
import 'package:flutter_test/flutter_test.dart';

CheckResult result(CheckKind check, CheckStatus status, {String? message, List<int> pages = const [], List<int> palePages = const [], List<TitleDifference> differences = const [],
    String eoNumber = '0001202612010024', String complexName = 'Постановление Правительства Российской Федерации от 30.11.2026 № 1648\n "Об утверждении Правил"'}) =>
  CheckResult(
    eoNumber: eoNumber,
    docId: 'id',
    complexName: complexName,
    pagesCount: 11,
    check: check,
    status: status,
    message: message,
    pages: pages,
    errorPages: const [],
    palePages: palePages,
    differences: differences,
    modelDifferences: const [],
  );

void main()
{
  test('в буфер - текст для человека: наименование, номер опубликования, ошибки', ()
  {
    final doc = DocumentChecks(result(CheckKind.blankPages, CheckStatus.failed, message: 'Пустые страницы: 3, 5', pages: const [3, 5]))
      .add(result(CheckKind.title, CheckStatus.warning, message: 'Наименование совпадает с первой страницей на 99.5%',
        differences: const [TitleDifference(card: 'статьи 20-[1] Федерального', page: 'статьи 20! []Федерального', pageRects: [])]));
    final ok = DocumentChecks(result(CheckKind.title, CheckStatus.passed));
    final other = DocumentChecks(result(CheckKind.title, CheckStatus.error, eoNumber: '0001202612010025',
      complexName: 'Приказ Министерства финансов Российской Федерации от 01.12.2026 № 10н'));
    expect(problemsCount([doc, ok, other]), 3);
    expect(exportProblems([doc, ok, other]),
      'Постановление Правительства Российской Федерации от 30.11.2026 № 1648 "Об утверждении Правил"\n'
      'Номер опубликования: 0001202612010024\n'
      'Ошибка: Пустые страницы: 3, 5\n'
      'Ошибка: Наименование: в карточке «статьи 20-[1] Федерального», на странице «статьи 20! []Федерального»\n'
      '\n'
      'Приказ Министерства финансов Российской Федерации от 01.12.2026 № 10н\n'
      'Номер опубликования: 0001202612010025\n'
      'Ошибка: Наименование: ${checkStatusLabel(CheckStatus.error)}');
  });

  test('наименование: отличия модели важнее распознавания, без отличий - другое наименование', ()
  {
    final ocr = [const TitleDifference(card: 'измене[н]ий', page: 'измене[и]ий', pageRects: [])];
    final byModel = result(CheckKind.title, CheckStatus.failed, message: 'Модель по изображению страницы: наименование не совпадает', differences: ocr)
      .copyWith(modelMatches: () => false, modelDifferences: const [TitleDifference(card: 'субсидий', page: 'субсидии', pageRects: [])]);
    expect(exportProblems([DocumentChecks(byModel)]), endsWith('Ошибка: Наименование: в карточке «субсидий», на странице «субсидии»'));
    final noModel = result(CheckKind.title, CheckStatus.warning, message: 'Наименование совпадает с первой страницей на 99.5%', differences: ocr);
    expect(exportProblems([DocumentChecks(noModel)]), endsWith('Ошибка: Наименование: в карточке «измене[н]ий», на странице «измене[и]ий»'));
    final other = result(CheckKind.title, CheckStatus.failed, message: 'Наименование совпадает с первой страницей на 31.2%');
    expect(exportProblems([DocumentChecks(other)]), endsWith('Ошибка: Наименование на первой странице не совпадает с карточкой'));
    final error = result(CheckKind.title, CheckStatus.error, message: 'Не удалось распознать первую страницу: таймаут');
    expect(exportProblems([DocumentChecks(error)]), endsWith('Ошибка: Наименование: Не удалось распознать первую страницу: таймаут'));
    expect(exportProblems([DocumentChecks(result(CheckKind.title, CheckStatus.passed))]), '');
  });

  test('бледный скан без пустых страниц - без «Пустые страницы:»', ()
  {
    final pale = result(CheckKind.blankPages, CheckStatus.warning, message: 'Плохое качество скана, бледные страницы: 1, 2', palePages: const [1, 2]);
    expect(exportProblems([DocumentChecks(pale)]), endsWith('Ошибка: Плохое качество скана, бледные страницы: 1, 2'));
    final both = result(CheckKind.blankPages, CheckStatus.failed, message: 'Пустые страницы: 3. Плохое качество скана, бледные страницы: 1, 2',
      pages: const [3], palePages: const [1, 2]);
    expect(exportProblems([DocumentChecks(both)]), endsWith('Ошибка: Пустые страницы: 3. Плохое качество скана, бледные страницы: 1, 2'));
  });
}
