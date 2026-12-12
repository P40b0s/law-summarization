import 'package:api_client/src/controls/settings/checker_panel.dart';
import 'package:api_client/src/controls/settings/connection_panel.dart';
import 'package:api_client/src/controls/settings/prompts_panel.dart';
import 'package:flutter/material.dart';

///Окно настроек: вкладки сохраняются каждая своей кнопкой, несохраненные изменения при переключении вкладок
///остаются. Подписанты - не здесь: они открываются из списков, к которым относятся
Future<void> showSettingsDialog(BuildContext context) =>
  showDialog(context: context, builder: (_) => const _SettingsDialog());

class _SettingsDialog extends StatelessWidget
{
  const _SettingsDialog();

  @override
  Widget build(BuildContext context)
  {
    final size = MediaQuery.sizeOf(context);
    return Dialog(
      clipBehavior: Clip.antiAlias,
      child: SizedBox(
        width: 820,
        height: size.height * 0.85,
        child: DefaultTabController(
          length: 3,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Padding(
                padding: const EdgeInsets.fromLTRB(24, 16, 8, 0),
                child: Row(
                  children: [
                    Expanded(child: Text('Настройки', style: Theme.of(context).textTheme.headlineSmall)),
                    IconButton(tooltip: 'Закрыть', icon: const Icon(Icons.close), onPressed: () => Navigator.pop(context)),
                  ],
                ),
              ),
              const TabBar(
                tabs: [
                  Tab(icon: Icon(Icons.lan), text: 'Подключение'),
                  Tab(icon: Icon(Icons.fact_check), text: 'Проверки'),
                  Tab(icon: Icon(Icons.edit_note), text: 'Промпты суммаризации'),
                ],
              ),
              const Expanded(
                child: TabBarView(
                  //колесо прокручивает поля, а не переключает вкладки
                  physics: NeverScrollableScrollPhysics(),
                  children: [ConnectionPanel(), CheckerSettingsPanel(), PromptsPanel()],
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
