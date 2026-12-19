import 'package:api_client/src/bindings/signals/signals.dart';
import 'package:api_client/src/controls/checks/check_style.dart';
import 'package:api_client/src/providers/checks_provider.dart';

///Проблемные документы (с учетом фильтра списка, без сверенных) для буфера обмена - текст для человека.
///По каждому документу: составное наименование одной строкой, номер опубликования и ошибки (по строке на проверку),
///документы разделены пустой строкой:
///```
///Постановление Правительства Российской Федерации от 30.11.2026 № 1648 "Об утверждении Правил"
///Номер опубликования: 0001202612010024
///Ошибка: Пустые страницы: 3, 5
///```
String exportProblems(Iterable<DocumentChecks> documents)
{
  final out = StringBuffer();
  for (final doc in documents)
  {
    if (doc.verifiedAt != null) continue;
    final problems = doc.results.where((r) => isProblem(r.status)).toList();
    if (problems.isEmpty) continue;
    if (out.isNotEmpty) out.write('\n');
    out
      ..writeln(_oneLine(doc.complexName))
      ..writeln('Номер опубликования: ${doc.eoNumber}');
    for (final result in problems)
    {
      out.writeln('Ошибка: ${_error(result)}');
    }
  }
  return out.toString().trimRight();
}

///Текст ошибки для человека. Наименование - где именно отличие, без процента совпадения: отличия модели (она читала
///изображение) если она ответила «не совпадает», иначе отличия сравнения с распознанным текстом (отличие в скобках),
///отличий нет - на странице другое наименование. Остальное - сообщение проверки с ее названием, если оно не начинается
///с него («Пустые страницы: 3, 5» - как есть, «Не удалось проверить страницы …» - «Пустые страницы: Не удалось …»),
///только бледный скан - как есть («Плохое качество скана, бледные страницы: 1, 2»)
String _error(CheckResult result)
{
  final label = checkLabel(result.check);
  if (result.check == CheckKind.title && result.status != CheckStatus.error)
  {
    final differences = result.modelMatches == false && result.modelDifferences.isNotEmpty ? result.modelDifferences : result.differences;
    if (differences.isEmpty)
    {
      return 'Наименование на первой странице не совпадает с карточкой';
    }
    return '$label: ${differences.map((d) => 'в карточке «${d.card}», на странице «${d.page}»').join('; ')}';
  }
  final text = result.message ?? _place(result) ?? checkStatusLabel(result.status);
  //пустых нет, только бледный скан: «Пустые страницы: Плохое качество скана» запутало бы
  final paleOnly = result.check == CheckKind.blankPages && result.pages.isEmpty && result.palePages.isNotEmpty;
  return paleOnly || text.toLowerCase().startsWith(label.toLowerCase()) ? text : '$label: $text';
}

///переносы и повторные пробелы `complexName` (реквизиты и наименование на разных строках) - в один пробел
String _oneLine(String text) => text.split(RegExp(r'\s+')).where((w) => w.isNotEmpty).join(' ');

String? _place(CheckResult result)
{
  final parts = [
    for (final d in result.differences) 'в карточке «${d.card}», на странице «${d.page}»',
    if (result.check == CheckKind.blankPages && result.pages.isNotEmpty) 'страницы ${result.pages.join(', ')}',
    if (result.check == CheckKind.pages && result.pages.isNotEmpty) 'повернутые страницы ${result.pages.join(', ')}',
    if (result.errorPages.isNotEmpty) 'не прочитаны страницы ${result.errorPages.join(', ')}',
    if (result.palePages.isNotEmpty) 'бледные страницы ${result.palePages.join(', ')}',
  ];
  return parts.isEmpty ? null : parts.join('; ');
}

///сколько проблемных результатов уйдет в буфер
int problemsCount(Iterable<DocumentChecks> documents) =>
  documents.fold(0, (n, doc) => doc.verifiedAt != null ? n : n + doc.results.where((r) => isProblem(r.status)).length);
