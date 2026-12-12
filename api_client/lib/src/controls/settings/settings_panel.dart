import 'package:flutter/material.dart';

///Вкладка окна настроек: пояснение и поля с прокруткой, внизу «Сохранить».
///Каждая вкладка сохраняется отдельно: часть настроек на сервере, часть в config.toml клиента
class SettingsPanelLayout extends StatelessWidget
{
  final bool loaded;
  final bool saving;
  final GlobalKey<FormState> form;
  final String intro;
  final List<Widget> children;
  final VoidCallback onSave;

  const SettingsPanelLayout({
    super.key,
    required this.loaded,
    required this.saving,
    required this.form,
    required this.intro,
    required this.children,
    required this.onSave,
  });

  @override
  Widget build(BuildContext context)
  {
    if (!loaded) return const Center(child: CircularProgressIndicator());
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Expanded(
          child: Form(
            key: form,
            child: ListView(
              padding: const EdgeInsets.fromLTRB(24, 16, 24, 16),
              children: [Text(intro), ...children],
            ),
          ),
        ),
        const Divider(height: 1),
        Padding(
          padding: const EdgeInsets.all(12),
          child: Align(
            alignment: Alignment.centerRight,
            child: FilledButton.icon(
              icon: saving
                ? const SizedBox(width: 16, height: 16, child: CircularProgressIndicator(strokeWidth: 2))
                : const Icon(Icons.save),
              label: const Text('Сохранить'),
              onPressed: saving ? null : onSave,
            ),
          ),
        ),
      ],
    );
  }
}

///Заголовок группы полей во вкладке
class SettingsSection extends StatelessWidget
{
  final String title;
  const SettingsSection(this.title, {super.key});

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(top: 16, bottom: 4),
    child: Text(title, style: Theme.of(context).textTheme.titleMedium?.copyWith(fontWeight: FontWeight.w600)),
  );
}
