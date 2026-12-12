import 'dart:async';
import 'package:api_client/src/bindings/signals/signals.dart';
import 'package:flutter/foundation.dart';

///Автообновление клиента (hub, `updater.rs`): hub проверяет обновления на сервере и скачивает их в фоне,
///скачанное - [UpdateReady]. Применяется перезапуском по [restart] или само при следующем запуске клиента
class UpdateService
{
  ///скачанное обновление, `null` - нет
  final ValueNotifier<UpdateReady?> ready = ValueNotifier(null);
  late final StreamSubscription _sub;

  UpdateService()
  {
    _sub = UpdateReady.rustSignalStream.listen((pack) => ready.value = pack.message);
  }

  ///Клиент завершается, Update.exe устанавливает обновление и запускает новую версию
  void restart() => ApplyUpdateRequest().sendSignalToRust();

  Future<void> dispose() async
  {
    await _sub.cancel();
    ready.dispose();
  }
}
