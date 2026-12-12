import 'package:api_client/src/controls/settings/prompts_panel.dart';
import 'package:flutter_test/flutter_test.dart';

void main()
{
  test('проверки промптов как на сервере', ()
  {
    expect(validatePrompt('summary', '  '), isNotNull);
    expect(validatePrompt('style', ''), isNull, reason: 'style можно выключить');
    expect(validatePrompt('ocr_note', ''), isNull, reason: 'ocr_note можно выключить');
    expect(validatePrompt('fragment', 'Фрагмент {document}, страницы {first_page}-{last_page} из {pages}'), isNull);
    expect(validatePrompt('fragment', 'Фрагмент {documnet}'), contains('{documnet}'));
    expect(validatePrompt('summary', 'текст с {скобками}'), isNull, reason: 'подстановки только у fragment');
  });
}
