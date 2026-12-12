import 'dart:async';
import 'package:api_client/src/bindings/signals/signals.dart';
import 'package:api_client/src/providers/documents_provider.dart';
import 'package:api_client/src/themes.dart';
import 'package:flutter/material.dart';

///Настройки интерфейса (тема, сортировка списка документов): hub читает их из секции `[ui]` config.toml клиента
///при запуске ([UiSettingsLoaded]), каждое изменение записывается обратно ([SaveUiSettingsRequest]).
///На сервере не хранятся: у каждого клиента свои
class UiSettingsService
{
  final DocumentsListProvider _documents;
  late final StreamSubscription _loadedSub;
  UiSettings _settings = const UiSettings(documentsSort: DocumentsSort.none, sortDescending: false, theme: UiTheme.light);

  UiSettingsService({required this._documents})
  {
    _loadedSub = UiSettingsLoaded.rustSignalStream.listen((pack) => _apply(pack.message.settings));
  }

  void toggleTheme() => _save(_settings.copyWith(theme: _settings.theme == UiTheme.dark ? UiTheme.light : UiTheme.dark));

  ///Тот же способ сортировки еще раз - смена направления
  void setDocumentsSort(DocumentsSort sort) => _save(sort == _settings.documentsSort
    ? _settings.copyWith(sortDescending: !_settings.sortDescending)
    : _settings.copyWith(documentsSort: sort, sortDescending: false));

  void _save(UiSettings settings)
  {
    _apply(settings);
    SaveUiSettingsRequest(settings: settings).sendSignalToRust();
  }

  void _apply(UiSettings settings)
  {
    _settings = settings;
    themeNotifier.value = settings.theme == UiTheme.dark ? ThemeMode.dark : ThemeMode.light;
    _documents.setSort(settings.documentsSort, settings.sortDescending);
  }

  Future<void> dispose() async => _loadedSub.cancel();
}
