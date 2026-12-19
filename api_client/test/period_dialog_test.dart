import 'package:api_client/src/controls/checks/period_dialog.dart';
import 'package:flutter/material.dart';
import 'package:flutter_localizations/flutter_localizations.dart';
import 'package:flutter_test/flutter_test.dart';

void main()
{
  testWidgets('один календарь: дни недели двумя буквами, переход к месяцу списками, период двумя кликами', (tester) async
  {
    tester.view.physicalSize = const Size(1920, 1080);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    DateTimeRange? result;
    await tester.pumpWidget(MaterialApp(
      locale: const Locale('ru', 'RU'),
      supportedLocales: const [Locale('ru', 'RU')],
      localizationsDelegates: GlobalMaterialLocalizations.delegates,
      home: Builder(builder: (context) => TextButton(
        onPressed: () async => result = await showCheckPeriodDialog(context,
          firstDate: DateTime(2021, 12, 19), lastDate: DateTime(2026, 12, 19),
          initial: DateTimeRange(start: DateTime(2026, 12, 18), end: DateTime(2026, 12, 18))),
        child: const Text('open'),
      )),
    ));
    await tester.tap(find.text('open'));
    await tester.pumpAndSettle();
    expect(tester.takeException(), isNull);
    for (final day in ['Пн', 'Вт', 'Ср', 'Чт', 'Пт', 'Сб', 'Вс'])
    {
      expect(find.text(day), findsOneWidget);
    }
    // май 2024: год и месяц списками
    await tester.tap(find.text('2026'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('2024').last);
    await tester.pumpAndSettle();
    await tester.tap(find.text('Декабрь'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Май').last);
    await tester.pumpAndSettle();
    await tester.tap(find.text('6').first);
    await tester.pump(const Duration(milliseconds: 400));
    await tester.tap(find.text('17').first);
    await tester.pumpAndSettle();
    expect(find.textContaining('дней: 12'), findsOneWidget);
    await tester.tap(find.text('Проверить'));
    await tester.pumpAndSettle();
    expect(result, DateTimeRange(start: DateTime(2024, 5, 6), end: DateTime(2024, 5, 17)));
  });
}
