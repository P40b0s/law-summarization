import 'dart:async';
import 'package:api_client/src/bindings/signals/signals.dart';
import 'package:api_client/src/controls/settings/settings_panel.dart';
import 'package:flutter/material.dart';

///Вкладка «Подключение» окна настроек: адрес сервера в config.toml клиента (у установленного клиента -
///в %APPDATA%\LawClient\, обновление и переустановка его не трогают). Читается при запуске: после сохранения нужен перезапуск
class ConnectionPanel extends StatefulWidget
{
  const ConnectionPanel({super.key});
  @override
  State<ConnectionPanel> createState() => _ConnectionPanelState();
}

class _ConnectionPanelState extends State<ConnectionPanel> with AutomaticKeepAliveClientMixin
{
  final _form = GlobalKey<FormState>();
  final List<StreamSubscription> _subs = [];
  final _url = TextEditingController();
  String _configPath = '';
  bool _envOverride = false;
  bool _loaded = false;
  bool _saving = false;
  ///адрес сохранен, но клиент работает со старым до перезапуска
  bool _restartNeeded = false;

  @override
  void initState()
  {
    super.initState();
    _subs.add(ConnectionSettings.rustSignalStream.listen((pack) => _onSettings(pack.message)));
    //неверный адрес или ошибка записи приходит общей ошибкой (ее показывает тост)
    _subs.add(ErrorSignal.rustSignalStream.listen((_) { if (mounted && _saving) setState(() => _saving = false); }));
    ConnectionSettingsRequest().sendSignalToRust();
  }

  void _onSettings(ConnectionSettings settings)
  {
    if (!mounted) return;
    setState(()
    {
      _url.text = settings.serverUrl;
      _configPath = settings.configPath;
      _envOverride = settings.envOverride;
      _restartNeeded = _restartNeeded || settings.saved;
      _saving = false;
      _loaded = true;
    });
  }

  ///Проверка повторяет проверку hub (`configuration::validate_server_url`)
  static String? _validate(String? text)
  {
    final url = text?.trim() ?? '';
    final uri = Uri.tryParse(url);
    final ok = (url.startsWith('http://') || url.startsWith('https://')) && uri != null && uri.host.isNotEmpty;
    return ok ? null : 'адрес вида http://10.0.0.2:8081';
  }

  void _save()
  {
    if (!_form.currentState!.validate()) return;
    setState(() => _saving = true);
    SaveServerUrlRequest(serverUrl: _url.text.trim()).sendSignalToRust();
  }

  @override
  void dispose()
  {
    for (final sub in _subs)
    {
      sub.cancel();
    }
    _url.dispose();
    super.dispose();
  }

  @override
  bool get wantKeepAlive => true;

  @override
  Widget build(BuildContext context)
  {
    super.build(context);
    final scheme = Theme.of(context).colorScheme;
    return SettingsPanelLayout(
      loaded: _loaded,
      saving: _saving,
      form: _form,
      onSave: _save,
      intro: 'Адрес сервера суммаризации: с него же клиент получает обновления. Хранится на этом компьютере '
        '(у каждого клиента свой) и применяется после перезапуска клиента.',
      children: [
        const SettingsSection('Сервер'),
        Padding(
          padding: const EdgeInsets.symmetric(vertical: 6),
          child: TextFormField(
            controller: _url,
            enabled: !_saving,
            decoration: InputDecoration(
              labelText: 'Адрес сервера',
              helperText: 'Сохраняется в $_configPath',
              helperMaxLines: 2,
              border: const OutlineInputBorder(),
            ),
            validator: _validate,
            autovalidateMode: AutovalidateMode.onUserInteraction,
            onFieldSubmitted: (_) => _save(),
          ),
        ),
        if (_envOverride)
          Padding(
            padding: const EdgeInsets.only(top: 8),
            child: Text('Задана переменная окружения APP_SERVER_URL: она перекрывает адрес из файла.',
              style: TextStyle(color: scheme.error)),
          ),
        if (_restartNeeded)
          Card(
            margin: const EdgeInsets.only(top: 16),
            color: scheme.primaryContainer,
            child: ListTile(
              leading: const Icon(Icons.restart_alt),
              title: const Text('Адрес сохранен'),
              subtitle: const Text('Клиент подключится к нему после перезапуска'),
              trailing: FilledButton(
                onPressed: () => RestartRequest().sendSignalToRust(),
                child: const Text('Перезапустить'),
              ),
            ),
          ),
      ],
    );
  }
}
