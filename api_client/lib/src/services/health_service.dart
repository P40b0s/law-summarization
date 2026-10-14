import 'dart:async';
import 'package:api_client/src/bindings/signals/signals.dart';
import 'package:api_client/src/providers/health_provider.dart';
import 'package:rinf/rinf.dart';

class HealthService 
{
  final HealthProvider provider = HealthProvider();
  late final StreamSubscription _sub;
  
  HealthService() 
  {
    _sub = ServiceHealth.rustSignalStream.listen((pack) => _onResponse(pack));
  }

  void _onResponse(RustSignalPack<ServiceHealth> pack) 
  {
    provider.changeState(pack.message.alive, pack.message.llamaAlive, pack.message.busy);
  }
  
  Future<void> dispose() async 
  {
    await _sub.cancel();
    provider.dispose();
  }
}