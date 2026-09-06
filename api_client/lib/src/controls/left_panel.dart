import 'package:api_client/src/controls/calendar.dart';
import 'package:api_client/src/controls/docs_list.dart';
import 'package:flutter/material.dart';

class Leftpanel extends StatelessWidget 
{
  const Leftpanel({super.key});
  @override
  Widget build(BuildContext context) 
  {
    return Column(children: 
    [
      Expanded(child: Calendar()),
      Expanded(child: DocumentsList()),
    ],);
              
  }
}


class HoverResizer extends StatefulWidget 
{
  // Функция, которая принимает состояние наведения и возвращает нужный виджет
  final Widget Function(BuildContext context, bool isHovered) builder;
  final Duration duration; // Скорость анимации

  const HoverResizer({
    super.key,
    required this.builder,
    this.duration = const Duration(milliseconds: 200),
  });

  @override
  State<HoverResizer> createState() => _HoverResizerState();
}

class _HoverResizerState extends State<HoverResizer> {
  bool _isHovered = false;

  @override
  Widget build(BuildContext context) {
    return MouseRegion(
      onEnter: (_) => setState(() => _isHovered = true),
      onExit: (_) => setState(() => _isHovered = false),
      cursor: SystemMouseCursors.click,
      // AnimatedSize плавно подстроится под любой изменившийся размер child
      child: AnimatedSize(
        duration: widget.duration,
        curve: Curves.easeInOut,
        child: widget.builder(context, _isHovered),
      ),
    );
  }
}