import 'dart:math' as math;
import 'package:api_client/src/controls/task_progress.dart';
import 'package:api_client/src/services.dart';
import 'package:flutter/material.dart';

///Единый значок состояния сервиса: доступность сервера и модели, а во время обработки - анимация и прогресс в подсказке
class ServiceStatus extends StatelessWidget
{
  const ServiceStatus({super.key});
  static const double size = 32.0;

  @override
  Widget build(BuildContext context)
  {
    final health = context.appServices.healthService.provider;
    final docs = context.appServices.taskProgressService.docsProvider;
    return ListenableBuilder(
      listenable: Listenable.merge([health, docs]),
      builder: (context, _)
      {
        if (health.date == null)
        {
          return _status(Icons.hourglass_empty, Colors.amber, 'Проверка сервера...');
        }
        if (!health.alive)
        {
          return _status(Icons.power_off_sharp, Colors.redAccent, 'Сервер недоступен с ${health.formattedDate}');
        }
        if (!health.llamaAlive)
        {
          return _status(Icons.warning_amber_rounded, Colors.orange, 'Сервер доступен, но модель (llama) не отвечает: ${health.formattedDate}');
        }
        if (docs.inProgress)
        {
          return Tooltip(
            waitDuration: const Duration(milliseconds: 300),
            richMessage: WidgetSpan(
              child: Padding(
                padding: const EdgeInsets.all(8.0),
                child: SizedBox(
                  width: 400,
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      TaskProgress(provider: context.appServices.taskProgressService.docsProvider),
                      const SizedBox(height: 8),
                      TaskProgress(provider: context.appServices.taskProgressService.pagesProvider),
                    ],
                  ),
                ),
              ),
            ),
            child: const FlippingHourglass(size: size),
          );
        }
        final busy = health.isBusy ? ', модель занята другим запросом' : '';
        return _status(Icons.power_rounded, Colors.lightGreen, 'Ожидание новых документов. Сервер доступен на ${health.formattedDate}$busy');
      },
    );
  }

  Widget _status(IconData icon, Color color, String message)
  {
    return Tooltip(
      message: message,
      child: Icon(icon, size: size, color: color),
    );
  }
}

///Песочные часы: песок пересыпается сверху вниз, затем часы переворачиваются.
///После поворота на 180° часы с песком внизу выглядят как часы с песком наверху, поэтому цикл замыкается без скачка
class FlippingHourglass extends StatefulWidget
{
  final double size;
  final Color color;
  const FlippingHourglass({super.key, required this.size, this.color = Colors.blueAccent});

  @override
  State<FlippingHourglass> createState() => _FlippingHourglassState();
}

class _FlippingHourglassState extends State<FlippingHourglass> with SingleTickerProviderStateMixin
{
  //доля цикла, после которой песок пересыпался и часы переворачиваются
  static const double _flipStart = 0.7;
  late final AnimationController _controller = AnimationController(
    vsync: this,
    duration: const Duration(milliseconds: 2400),
  )..repeat();

  @override
  void dispose()
  {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context)
  {
    return AnimatedBuilder(
      animation: _controller,
      builder: (context, _)
      {
        final t = _controller.value;
        final IconData icon;
        double angle = 0;
        if (t < _flipStart / 2)
        {
          icon = Icons.hourglass_top;
        }
        else if (t < _flipStart)
        {
          icon = Icons.hourglass_bottom;
        }
        else
        {
          icon = Icons.hourglass_bottom;
          final flip = Curves.easeInOut.transform((t - _flipStart) / (1 - _flipStart));
          angle = math.pi * flip;
        }
        return Transform.rotate(
          angle: angle,
          child: Icon(icon, size: widget.size, color: widget.color),
        );
      },
    );
  }
}
