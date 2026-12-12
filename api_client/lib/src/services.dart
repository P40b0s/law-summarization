import 'package:api_client/src/events/calendar_events.dart';
import 'package:api_client/src/events/documents_events.dart';
import 'package:api_client/src/services/calendar_service.dart';
import 'package:api_client/src/services/checks_service.dart';
import 'package:api_client/src/services/documents_service.dart';
import 'package:api_client/src/services/error_service.dart';
import 'package:api_client/src/services/health_service.dart';
import 'package:api_client/src/services/image_viewer_service.dart';
import 'package:api_client/src/services/task_progress_service.dart';
import 'package:api_client/src/services/ui_settings_service.dart';
import 'package:api_client/src/services/update_service.dart';
import 'package:flutter/material.dart';

class EventBus
{
  final DocumentEvents documentEvents = DocumentEvents();
  final CalendarEvents calendarEvents = CalendarEvents();
  //Todo необходимо сделать вызовы rust сигналов 
  EventBus();
}

class AppServices
{
  static late final AppServices I;
  final EventBus eventBus = EventBus();
  late DocumentsService documentsService;
  late CalendarService calendarService;
  late ImageViewerService imageViewerService;
  late ErrorService errorService;
  late HealthService healthService;
  late TaskProgressService taskProgressService;
  late ChecksService checksService;
  late UiSettingsService uiSettingsService;
  late UpdateService updateService;
  AppServices._()
  {
    errorService = ErrorService();
    documentsService = DocumentsService(eventBus: eventBus, errorService: errorService);
    //подписка до initializeRust: hub отправляет настройки сразу после чтения config.toml
    uiSettingsService = UiSettingsService(documents: documentsService.provider);
    calendarService = CalendarService(eventBus: eventBus);
    imageViewerService = ImageViewerService(eventBus: eventBus, errorService: errorService);
    healthService = HealthService();
    taskProgressService = TaskProgressService();
    updateService = UpdateService();
    checksService = ChecksService(
      errorService: errorService,
      viewer: ImageViewerService(eventBus: eventBus, errorService: errorService, followDocuments: false),
    );
  }
  static void init()
  {
    I = AppServices._();
  }

  Future<void> dispose() async 
  {
    await uiSettingsService.dispose();
    await documentsService.dispose();
    await calendarService.dispose();
    await imageViewerService.dispose();
    await errorService.dispose();
    await healthService.dispose();
    await checksService.viewer.dispose();
    await checksService.dispose();
    await updateService.dispose();
    
  }
}

extension DocumentEventsX on BuildContext 
{
  AppServices get appServices => AppServices.I;
}
