import 'dart:io' as io;

import 'package:api_client/src/controls/checks/checks_tab.dart';
import 'package:api_client/src/controls/document_widget.dart';
import 'package:api_client/src/controls/image_viewer.dart';
import 'package:api_client/src/controls/left_panel.dart';
import 'package:api_client/src/controls/gpu_status.dart';
import 'package:api_client/src/controls/service_status.dart';
import 'package:api_client/src/controls/toast.dart';
import 'package:api_client/src/controls/update_button.dart';
import 'package:api_client/src/controls/settings/settings_dialog.dart';
import 'package:api_client/src/events/documents_events.dart';
import 'package:api_client/src/providers/error_provider.dart';
import 'package:flutter_localizations/flutter_localizations.dart';
import 'package:api_client/src/services.dart';
import 'package:api_client/src/themes.dart';
import 'package:provider/provider.dart';
import 'package:rinf/rinf.dart';
import 'src/bindings/bindings.dart';
import 'package:flutter/material.dart';

Future<void> main() async 
{
  WidgetsFlutterBinding.ensureInitialized();
  AppServices.init();
  await initializeRust(assignRustSignal);
  AppLifecycleListener(
    onExitRequested: () async 
    {
      finalizeRust(); // Завершаем асинхронный рантайм Rust.
      debugPrint("Рантайм rust успешно выгружен");
      return io.exit(0); 
    },
  );
  runApp(const MyApp());
}

class MyApp extends StatelessWidget 
{
  const MyApp({super.key});
  @override
  Widget build(BuildContext context) 
  {
    return MultiProvider(providers: [
      ChangeNotifierProvider.value(
            value: context.appServices.errorService.provider),
    ],
    child:  ValueListenableBuilder<ThemeMode>(
      valueListenable: themeNotifier,
      builder: (_, ThemeMode currentMode, _) {
        return MaterialApp(
      title: 'Сервис суммаризации',
      theme: AppTheme.light,
      darkTheme: AppTheme.dark,
      themeMode: currentMode,
      locale: const Locale('ru', 'RU'),
      
      // Поддерживаемые языки
      supportedLocales: const [
        Locale('en', 'US'),
        Locale('ru', 'RU'),
      ],
      localizationsDelegates: const [
        GlobalMaterialLocalizations.delegate,
        GlobalWidgetsLocalizations.delegate,
        GlobalCupertinoLocalizations.delegate,
      ],
      builder: (context, child) => ToastOverlay(child: child!),
      home: DefaultTabController(
        length: 2,
        child: Scaffold(
        appBar: AppBar(
          title: const Text('Проверка документов сервиса суммаризации'), 
          shape: Border(bottom: BorderSide(color: Theme.of(context).colorScheme.primary)),
          leading: const ServiceStatus(),
          actions: [
                    const UpdateButton(),
                    const GpuStatus(),
                    IconButton(
                      icon: Icon(currentMode.isDark ? Icons.wb_sunny : Icons.nightlight_round),
                      tooltip: currentMode.isDark ? 'Светлая тема' : 'Темная тема',
                      onPressed: () => context.appServices.uiSettingsService.toggleTheme(),
                    ),
                    //context из MyApp.build выше MaterialApp - в нем нет Navigator, showDialog упадет.
                    //Builder дает context внутри home
                    Builder(
                      builder: (context) => IconButton(
                        icon: const Icon(Icons.settings),
                        tooltip: 'Настройки',
                        onPressed: () => showSettingsDialog(context),
                      ),
                    ),
                    //Это второй способ использовать провайдера из error_service
                    //точно так же можно добавить других провайдеров и использовать их в виджетах
                    //а не делать привязку к провадеру внутри
                    Consumer<ErrorProvider>(
                      builder: (context, errorProvider, _) => IconButton(
                        icon: Badge(
                          isLabelVisible: errorProvider.count > 0,
                          label: Text('${errorProvider.count}'),
                          child: const Icon(Icons.history),
                        ),
                        tooltip: 'Уведомления',
                        onPressed: () => RecentErrorsPanel.show(context),
                      ),
              ),
        ],
          bottom: const TabBar(
            tabs: [
              Tab(icon: Icon(Icons.summarize), text: 'Суммаризация'),
              Tab(icon: Icon(Icons.fact_check), text: 'Проверки'),
            ],
          ),
        ),
        
        body: TabBarView(
          //вкладки переключаются только по заголовкам: колесо и перетаскивание используются внутри вкладок
          physics: const NeverScrollableScrollPhysics(),
          children: [
          Padding(padding: EdgeInsets.all(30),
          child: Row(
            textDirection: TextDirection.ltr,
            children: [
              SizedBox(width: 480,  child: Leftpanel()),
              SizedBox(width: 600, child: ImageViewer()),
              Expanded(child: StreamBuilder<DocSelectedEvent>(
                stream: context.appServices.eventBus.documentEvents.docSelectedEvent,
                builder: (_, snapshot)
                {
                  if(snapshot.hasData)
                  {
                    return DocumentWidget(key: Key(snapshot.data!.doc.docId), document:  snapshot.data!.doc,);
                  }
                  else
                  {
                    return SizedBox.shrink();
                  }
                  
                },))
            
            ]
          ),
        ),
          const ChecksTab(),
        ]),
        )
        )
      );
      }
    )
    );
  }
}