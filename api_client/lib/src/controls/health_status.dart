

import 'package:api_client/src/services.dart';
import 'package:flutter/material.dart';

class HealthStatus extends StatelessWidget 
{
  const HealthStatus({super.key});
  @override
  Widget build(BuildContext context) 
  {
    const double size = 36.0;
     return ListenableBuilder(
      listenable: context.appServices.healthService.provider,
      builder: (_, _)
      {
        if(context.appServices.healthService.provider.date == null)
        {
          return Tooltip(
            message: "Проверка сервера в процессе...",
            child: Icon(Icons.hourglass_empty, size: size ,color: const Color.fromARGB(179, 252, 193, 0),)
            );
        }
        else if(context.appServices.healthService.provider.alive)
        {
          if(context.appServices.healthService.provider.isBusy)
          {
            return Tooltip(
                    message: "Сервер в процессе обработки: ${context.appServices.healthService.provider.formattedDate}",
                    child: Icon(Icons.hourglass_empty, size: size  ,color: const Color.fromARGB(255, 240, 216, 83),)
                    );
          }
          else
          {
            return Tooltip(
                    message: "Сервер доступен на ${context.appServices.healthService.provider.formattedDate}",
                    child: Icon(Icons.power_rounded, size: size ,color: Colors.lightGreen,)
                    );
          }
          
        }
        else
        {
          return Tooltip(
            message: "Сервер не доступен с ${context.appServices.healthService.provider.formattedDate}",
            child: Icon(Icons.power_off_sharp, size: size ,color: Colors.redAccent,)
            );
        }
      }
     );       
  }
}