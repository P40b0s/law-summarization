import 'package:api_client/src/bindings/signals/signals.dart';
import 'package:api_client/src/services.dart';
import 'package:flutter/material.dart';

///Температура видеокарты машины с моделью в шапке, подробности - в подсказке.
///Пока сервер не прислал метрик (не задан `gpu.metrics_url`) - ничего не показывается
class GpuStatus extends StatelessWidget
{
  const GpuStatus({super.key});

  ///цвет температуры: llama-server ограничивает мощность из-за перегрева (см. deploy/llama-server.service)
  static Color temperatureColor(double t) => t >= 85 ? Colors.red : t >= 75 ? Colors.orange : Colors.green;

  @override
  Widget build(BuildContext context)
  {
    final health = context.appServices.healthService;
    return ListenableBuilder(
      listenable: Listenable.merge([health.gpu, health.provider]),
      builder: (context, _)
      {
        final stats = health.gpu.value;
        //сервер недоступен - последние метрики устарели
        if (stats == null || !health.provider.alive) return const SizedBox.shrink();
        final error = stats.error;
        if (error != null || stats.gpus.isEmpty)
        {
          return Tooltip(
            message: 'Метрики видеокарты недоступны: ${error ?? 'нет данных'}',
            child: const Padding(
              padding: EdgeInsets.symmetric(horizontal: 8),
              child: Icon(Icons.device_thermostat, color: Colors.grey),
            ),
          );
        }
        //самая горячая карта
        final hottest = stats.gpus.reduce((a, b) => a.temperatureC >= b.temperatureC ? a : b);
        final color = temperatureColor(hottest.temperatureC);
        return Tooltip(
          richMessage: TextSpan(children: [
            for (final (i, gpu) in stats.gpus.indexed) ...[
              if (i > 0) const TextSpan(text: '\n\n'),
              TextSpan(text: gpu.name.isEmpty ? 'GPU ${i + 1}' : gpu.name, style: const TextStyle(fontWeight: FontWeight.bold)),
              TextSpan(text: '\n${_details(gpu)}'),
            ],
          ]),
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 8),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                Icon(Icons.device_thermostat, color: color),
                Text('${hottest.temperatureC.round()}°C', style: TextStyle(fontSize: 16, fontWeight: FontWeight.w600, color: color)),
                const SizedBox(width: 10),
                Icon(Icons.memory, size: 20, color: Theme.of(context).colorScheme.onSurfaceVariant),
                const SizedBox(width: 2),
                Text('${hottest.utilizationPercent.round()}%', style: const TextStyle(fontSize: 16)),
              ],
            ),
          ),
        );
      },
    );
  }

  static String _details(GpuInfo gpu)
  {
    final limit = gpu.powerLimitW;
    final fan = gpu.fanPercent;
    return [
      'Температура: ${gpu.temperatureC.round()}°C',
      'Загрузка: ${gpu.utilizationPercent.round()}%',
      'Память: ${(gpu.memoryUsedMb / 1024).toStringAsFixed(1)} из ${(gpu.memoryTotalMb / 1024).toStringAsFixed(1)} ГБ',
      'Мощность: ${gpu.powerW.round()}${limit == null ? '' : ' из ${limit.round()}'} Вт',
      if (fan != null) 'Вентилятор: ${fan.round()}%',
    ].join('\n');
  }
}
