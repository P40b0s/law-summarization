import 'package:api_client/src/bindings/signals/signals.dart';
import 'package:api_client/src/controls/checks/check_style.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

void main()
{
  const base = TextStyle(fontSize: 17);
  final highlight = differenceStyle();

  ///текст частей: выделенные в квадратных скобках, рамка пустого отличия - `[]`
  String parts(TextSpan span) => span.children!.map((c) => switch (c)
  {
    TextSpan(style: final s, text: final t) when s == highlight => '[$t]',
    TextSpan(text: final t) => t!,
    _ => '[]',
  }).join();

  test('отличия выделяются в наименовании', ()
  {
    const name = 'О внесении изменений в акты';
    expect(parts(highlightSpans(name, const [CardSpan(start: 17, end: 18), CardSpan(start: 2, end: 10)], base, highlight)),
      'О [внесении] измене[н]ий в акты');
    //пустой диапазон - рамка, за пределами текста - пропускается
    expect(parts(highlightSpans(name, const [CardSpan(start: 10, end: 10), CardSpan(start: 20, end: 99)], base, highlight)),
      'О внесении[] изменений в акты');
    //пересекающийся с предыдущим - пропускается
    expect(parts(highlightSpans(name, const [CardSpan(start: 5, end: 12), CardSpan(start: 2, end: 10)], base, highlight)),
      'О [внесении] изменений в акты');
    expect(parts(highlightSpans(name, const [], base, highlight)), name);
  });
}
