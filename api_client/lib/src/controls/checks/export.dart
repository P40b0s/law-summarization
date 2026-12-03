import 'dart:convert';

import 'package:api_client/src/bindings/signals/signals.dart';
import 'package:api_client/src/controls/checks/check_style.dart';
import 'package:api_client/src/providers/checks_provider.dart';

///Карточка документа на портале
String documentUrl(String eoNumber) => 'http://publication.pravo.gov.ru/document/$eoNumber';

///Проблемные результаты документов (с учетом фильтра списка) для буфера обмена: JSON-массив
///`[{"url", "document", "check", "status", "place", "message"}]`, `place` - где ошибка: отличия наименования
///или номера страниц
String exportProblems(Iterable<DocumentChecks> documents)
{
  final items = [
    for (final doc in documents)
      for (final result in doc.results)
        if (isProblem(result.status))
          {
            'url': documentUrl(doc.eoNumber),
            'document': doc.complexName.split('\n').first.trim(),
            'check': checkLabel(result.check),
            'status': checkStatusLabel(result.status),
            'place': ?_place(result),
            'message': ?result.message,
          },
  ];
  return const JsonEncoder.withIndent('  ').convert(items);
}

String? _place(CheckResult result)
{
  final parts = [
    for (final d in result.differences) 'в карточке «${d.card}», на странице «${d.page}»',
    if (result.check == CheckKind.blankPages && result.pages.isNotEmpty) 'страницы ${result.pages.join(', ')}',
    if (result.errorPages.isNotEmpty) 'не прочитаны страницы ${result.errorPages.join(', ')}',
  ];
  return parts.isEmpty ? null : parts.join('; ');
}

///сколько проблемных результатов уйдет в буфер
int problemsCount(Iterable<DocumentChecks> documents) =>
  documents.fold(0, (n, doc) => n + doc.results.where((r) => isProblem(r.status)).length);
