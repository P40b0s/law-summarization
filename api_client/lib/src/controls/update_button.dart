import 'package:api_client/src/bindings/signals/signals.dart';
import 'package:api_client/src/services.dart';
import 'package:flutter/material.dart';

///Кнопка в заголовке, видна, когда обновление скачано: подтверждение и перезапуск с установкой
class UpdateButton extends StatelessWidget
{
  const UpdateButton({super.key});

  @override
  Widget build(BuildContext context)
  {
    final service = context.appServices.updateService;
    return ValueListenableBuilder<UpdateReady?>(
      valueListenable: service.ready,
      builder: (context, update, _) => update == null
        ? const SizedBox.shrink()
        : IconButton(
            icon: Badge(child: Icon(Icons.system_update_alt, color: Theme.of(context).colorScheme.primary)),
            tooltip: 'Доступно обновление ${update.version}',
            onPressed: () => _confirm(context, update, service.restart),
          ),
    );
  }

  Future<void> _confirm(BuildContext context, UpdateReady update, VoidCallback restart) async
  {
    final ok = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text('Обновление ${update.currentVersion} → ${update.version}'),
        content: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 560, maxHeight: 400),
          child: SingleChildScrollView(child: Text(
            update.notes.trim().isEmpty
              ? 'Клиент будет перезапущен. Если не обновляться сейчас, обновление установится при следующем запуске.'
              : '${update.notes.trim()}\n\nКлиент будет перезапущен. Если не обновляться сейчас, обновление установится при следующем запуске.',
          )),
        ),
        actions: [
          TextButton(onPressed: () => Navigator.pop(context, false), child: const Text('Позже')),
          FilledButton(onPressed: () => Navigator.pop(context, true), child: const Text('Перезапустить')),
        ],
      ),
    );
    if (ok == true) restart();
  }
}
