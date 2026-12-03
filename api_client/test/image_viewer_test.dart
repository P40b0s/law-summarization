import 'dart:typed_data';

import 'package:api_client/src/controls/image_viewer.dart';
import 'package:api_client/src/services.dart';
import 'package:api_client/src/services/error_service.dart';
import 'package:api_client/src/services/image_viewer_service.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

///PNG 1x1 (содержимое не важно: проверяется полоса лупы)
final _png = Uint8List.fromList([
  0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01,
  0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41,
  0x54, 0x78, 0x9C, 0x63, 0xF8, 0xFF, 0xFF, 0x3F, 0x00, 0x05, 0xFE, 0x02, 0xFE, 0xA7, 0x35, 0x81, 0x84, 0x00, 0x00, 0x00,
  0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
]);

void main()
{
  test('размер PNG из заголовка', ()
  {
    expect(pngSize(_png), const Size(1, 1));
    expect(pngSize(Uint8List.fromList([1, 2, 3])), isNull);
  });

  testWidgets('рамки отличий - поверх своей страницы, в лупе тоже', (tester) async
  {
    tester.view.physicalSize = const Size(800, 1100);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final service = ImageViewerService(eventBus: EventBus(), errorService: ErrorService(), followDocuments: false);
    service.provider.setDocument('doc', 1, 3);
    service.provider.setMarks({1: [const Rect.fromLTRB(0.2, 0.2, 0.3, 0.25)]});
    service.provider.changePage(1, _png);
    await tester.pumpWidget(MaterialApp(home: Scaffold(body: ImageViewer(service: service))));
    await tester.pumpAndSettle();
    int marks() => find.byType(CustomPaint).evaluate()
      .where((e) => (e.widget as CustomPaint).painter.runtimeType.toString() == '_MarksPainter').length;
    expect(marks(), 1);
    final area = tester.getRect(find.byType(Image));
    final mouse = await tester.createGesture(kind: PointerDeviceKind.mouse, buttons: kSecondaryMouseButton);
    await mouse.down(area.center);
    await tester.pump();
    expect(marks(), 2, reason: 'в лупе тоже');
    await mouse.up();
    service.provider.changePage(2, _png);
    await tester.pump();
    expect(marks(), 0, reason: 'на второй странице рамок нет');
  });

  testWidgets('лупа: правая кнопка - полоса с увеличением, колесо - масштаб, отпустил - пропала', (tester) async
  {
    tester.view.physicalSize = const Size(800, 1100);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final service = ImageViewerService(eventBus: EventBus(), errorService: ErrorService(), followDocuments: false);
    service.provider.setDocument('doc', 1, 3);
    service.provider.changePage(1, _png);
    await tester.pumpWidget(MaterialApp(home: Scaffold(body: ImageViewer(service: service))));
    await tester.pumpAndSettle();
    final area = tester.getRect(find.byType(Image));
    //увеличение лупы - матрица Transform внутри полосы
    double? zoom() => tester.widgetList<Transform>(find.descendant(of: find.byType(ClipRect), matching: find.byType(Transform)))
      .map((t) => t.transform.getMaxScaleOnAxis())
      .where((s) => s > 1)
      .firstOrNull;
    expect(zoom(), isNull);

    final mouse = await tester.createGesture(kind: PointerDeviceKind.mouse, buttons: kSecondaryMouseButton);
    await mouse.down(area.center);
    await tester.pump();
    expect(zoom(), 2);
    //полоса во всю ширину, вокруг курсора
    final strip = tester.getRect(find.byType(ClipRect).last);
    expect(strip.width, area.width);
    expect(strip.center.dy, closeTo(area.center.dy, 1));

    //ведется за курсором
    await mouse.moveTo(area.center + const Offset(0, 100));
    await tester.pump();
    expect(tester.getRect(find.byType(ClipRect).last).center.dy, closeTo(area.center.dy + 100, 1));

    //колесо при зажатой кнопке - увеличение, страница не листается
    await tester.sendEventToBinding(PointerScrollEvent(position: area.center, scrollDelta: Offset(0, -20)));
    await tester.pump();
    expect(zoom(), 2.25);
    expect(service.provider.currentPage, 1);
    for (var i = 0; i < 20; i++)
    {
      await tester.sendEventToBinding(PointerScrollEvent(position: area.center, scrollDelta: Offset(0, -20)));
    }
    await tester.pump();
    expect(zoom(), 4);

    await mouse.up();
    await tester.pump();
    expect(zoom(), isNull);
  });
}
