import 'package:api_client/src/providers/task_progress_provider.dart';
import 'package:flutter/material.dart';

///Полоса прогресса обработки (документов или страниц)
class TaskProgress<T extends Progress> extends StatelessWidget 
{
  final double height;
  final double borderRadius;
  final T provider;
  const TaskProgress(
    {
      required this.provider,
      super.key,
      this.height = 12.0,
      this.borderRadius = 8.0,
    });
 @override
  Widget build(BuildContext context) 
  {
    // Получаем доступ к вашему провайдеру страниц (замените на ваш способ: GetIt, Provider, или синглтон)
    // Например: final progressModel = GetIt.I<PageProvider>(); или через статическое поле:
    final progressModel = provider; 

    return ListenableBuilder(
      listenable: progressModel,
      builder: (context, child) 
      {
        final currentProgress = progressModel.animatedProgress;
        final progressColor = progressModel.getProgressColor(progressModel.barProgress);

        return Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          mainAxisSize: MainAxisSize.min,
          children: [
            // Верхняя информационная строка
            Row(
              mainAxisAlignment: MainAxisAlignment.spaceBetween,
              children: [
                Text(
                  progressModel.titleText,
                  style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 14),
                ),
                Text(
                  '${progressModel.progress} / ${progressModel.count} (${(currentProgress * 100).toStringAsFixed(1)}%)',
                  style: const TextStyle(color: Colors.grey, fontSize: 13, fontWeight: FontWeight.w500),
                ),
              ],
            ),
            const SizedBox(height: 8),
            
            // Линия прогресс-бара
            Container(
              height: height,
              decoration: BoxDecoration(
                color: Colors.grey.shade200,
                borderRadius: BorderRadius.circular(borderRadius),
              ),
              child: LayoutBuilder(
                builder: (context, constraints) {
                  return Align(
                    alignment: Alignment.centerLeft,
                    child: Container(
                      // Ширина рассчитывается на основе значения из AnimationController
                      width: constraints.maxWidth * currentProgress,
                      decoration: BoxDecoration(
                        color: progressColor,
                        borderRadius: BorderRadius.circular(borderRadius),
                      ),
                    ),
                  );
                },
              ),
            ),
            if (progressModel.stageText != null)
              Padding(
                padding: const EdgeInsets.only(top: 4),
                child: Text(progressModel.stageText!, style: const TextStyle(color: Colors.grey, fontSize: 12)),
              ),
          ],
        );
      },
    );
  }
}
