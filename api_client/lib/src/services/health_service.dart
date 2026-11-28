import 'dart:async';
import 'package:api_client/src/bindings/signals/signals.dart';
import 'package:api_client/src/providers/health_provider.dart';
import 'package:flutter/foundation.dart';
import 'package:rinf/rinf.dart';

class HealthService 
{
  final HealthProvider provider = HealthProvider();
  ///последние метрики видеокарт машины с моделью, `null` - не настроены на сервере или еще не пришли
  final ValueNotifier<GpuStatsUpdated?> gpu = ValueNotifier(null);
  late final StreamSubscription _sub;
  late final StreamSubscription _gpuSub;
  
  HealthService() 
  {
    _sub = ServiceHealth.rustSignalStream.listen((pack) => _onResponse(pack));
    _gpuSub = GpuStatsUpdated.rustSignalStream.listen((pack) => gpu.value = pack.message);
  }

  void _onResponse(RustSignalPack<ServiceHealth> pack) 
  {
    provider.changeState(pack.message.alive, pack.message.llamaAlive, pack.message.busy);
  }
  
  Future<void> dispose() async 
  {
    await _sub.cancel();
    await _gpuSub.cancel();
    gpu.dispose();
    provider.dispose();
  }
}