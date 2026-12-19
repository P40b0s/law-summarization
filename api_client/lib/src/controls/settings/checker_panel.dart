import 'dart:async';
import 'package:api_client/src/bindings/signals/signals.dart';
import 'package:api_client/src/controls/settings/settings_panel.dart';
import 'package:api_client/src/services.dart';
import 'package:flutter/material.dart';

///Вкладка «Проверки» окна настроек: подбираемые параметры проверок, применяются на сервере без перезапуска
///и сохраняются в config.toml сервера
class CheckerSettingsPanel extends StatefulWidget
{
  const CheckerSettingsPanel({super.key});
  @override
  State<CheckerSettingsPanel> createState() => _CheckerSettingsPanelState();
}

class _CheckerSettingsPanelState extends State<CheckerSettingsPanel> with AutomaticKeepAliveClientMixin
{
  final _form = GlobalKey<FormState>();
  final List<StreamSubscription> _subs = [];
  final _maxPdfMb = TextEditingController();
  final _inkThreshold = TextEditingController();
  final _minInkRatio = TextEditingController();
  final _margin = TextEditingController();
  final _markWidth = TextEditingController();
  final _markHeight = TextEditingController();
  final _paleThreshold = TextEditingController();
  final _paleDark = TextEditingController();
  final _palePages = TextEditingController();
  bool _paleEnabled = true;
  final _warningFrom = TextEditingController();
  final _warningTo = TextEditingController();
  final _modelFrom = TextEditingController();
  final _preamble = TextEditingController();
  final _operative = TextEditingController();
  final _stampMinWidth = TextEditingController();
  final _stampMinHeight = TextEditingController();
  final _stampMaxWidth = TextEditingController();
  final _stampMaxHeight = TextEditingController();
  final _stampEdge = TextEditingController();
  final _stampSideFill = TextEditingController();
  final _stampMinSides = TextEditingController();
  final _stampGap = TextEditingController();
  final _speck = TextEditingController();
  bool _stampsEnabled = true;
  bool _eraseCorners = true;
  bool _titleEnabled = true;
  bool _pagesRotation = true;
  bool _secondOpinion = true;
  bool _loaded = false;
  bool _saving = false;

  @override
  void initState()
  {
    super.initState();
    _subs.add(CheckerSettingsResponse.rustSignalStream.listen((pack) => _onSettings(pack.message)));
    //отказ сервера приходит общей ошибкой (ее показывает тост), окно остается открытым для исправления
    _subs.add(ErrorSignal.rustSignalStream.listen((_) { if (mounted && _saving) setState(() => _saving = false); }));
    context.appServices.checksService.requestSettings();
  }

  void _onSettings(CheckerSettingsResponse response)
  {
    if (!mounted) return;
    if (response.saved)
    {
      context.appServices.checksService.settingsSaved();
      setState(() => _saving = false);
      return;
    }
    final s = response.settings;
    setState(()
    {
      _maxPdfMb.text = '${s.maxPdfMb}';
      _inkThreshold.text = '${s.inkThreshold}';
      _minInkRatio.text = _number(s.minInkRatio);
      _margin.text = '${s.marginPercent}';
      _markWidth.text = _number(s.markMaxWidthPercent);
      _markHeight.text = _number(s.markMaxHeightPercent);
      _paleEnabled = s.paleEnabled;
      _paleThreshold.text = '${s.paleThreshold}';
      _paleDark.text = _number(s.paleDarkPercent);
      _palePages.text = _number(s.palePagesPercent);
      _warningFrom.text = _number(s.warningFrom * 100);
      _warningTo.text = _number(s.warningTo * 100);
      _modelFrom.text = _number(s.modelFrom * 100);
      _titleEnabled = s.titleEnabled;
      _pagesRotation = s.pagesRotation;
      _secondOpinion = s.modelSecondOpinion;
      _preamble.text = s.titlePreamble.join('\n');
      _operative.text = s.titleOperative.join('\n');
      _stampsEnabled = s.stampsEnabled;
      _eraseCorners = s.eraseCorners;
      _stampMinWidth.text = _number(s.stampsMinWidthPercent);
      _stampMinHeight.text = _number(s.stampsMinHeightPercent);
      _stampMaxWidth.text = _number(s.stampsMaxWidthPercent);
      _stampMaxHeight.text = _number(s.stampsMaxHeightPercent);
      _stampEdge.text = _number(s.stampsEdgePercent);
      _stampSideFill.text = _number(s.stampsSideFillPercent);
      _stampMinSides.text = '${s.stampsMinSides}';
      _stampGap.text = _number(s.stampsGapMm);
      _speck.text = _number(s.speckMm);
      _loaded = true;
    });
  }

  ///f32 с сервера без хвоста `0.00019999999`: 6 значащих цифр, без лишних нулей
  static String _number(double value)
  {
    final text = value.toStringAsPrecision(6);
    return text.contains('.') ? text.replaceFirst(RegExp(r'\.?0+$'), '') : text;
  }

  static double? _parse(String text) => double.tryParse(text.trim().replaceAll(',', '.'));

  ///строки списка: по одной на строку, пустые пропускаются
  static List<String> _lines(String text) => text.split('\n').map((l) => l.trim()).where((l) => l.isNotEmpty).toList();

  void _save()
  {
    if (!_form.currentState!.validate()) return;
    setState(() => _saving = true);
    context.appServices.checksService.saveSettings(CheckerSettings(
      maxPdfMb: int.parse(_maxPdfMb.text.trim()),
      inkThreshold: int.parse(_inkThreshold.text.trim()),
      minInkRatio: _parse(_minInkRatio.text)!,
      marginPercent: int.parse(_margin.text.trim()),
      markMaxWidthPercent: _parse(_markWidth.text)!,
      markMaxHeightPercent: _parse(_markHeight.text)!,
      paleEnabled: _paleEnabled,
      paleThreshold: int.parse(_paleThreshold.text.trim()),
      paleDarkPercent: _parse(_paleDark.text)!,
      palePagesPercent: _parse(_palePages.text)!,
      titleEnabled: _titleEnabled,
      pagesRotation: _pagesRotation,
      warningFrom: _parse(_warningFrom.text)! / 100,
      warningTo: _parse(_warningTo.text)! / 100,
      modelSecondOpinion: _secondOpinion,
      modelFrom: _parse(_modelFrom.text)! / 100,
      titlePreamble: _lines(_preamble.text),
      titleOperative: _lines(_operative.text),
      stampsEnabled: _stampsEnabled,
      stampsMinWidthPercent: _parse(_stampMinWidth.text)!,
      stampsMinHeightPercent: _parse(_stampMinHeight.text)!,
      stampsMaxWidthPercent: _parse(_stampMaxWidth.text)!,
      stampsMaxHeightPercent: _parse(_stampMaxHeight.text)!,
      stampsEdgePercent: _parse(_stampEdge.text)!,
      stampsSideFillPercent: _parse(_stampSideFill.text)!,
      stampsMinSides: int.parse(_stampMinSides.text.trim()),
      stampsGapMm: _parse(_stampGap.text)!,
      speckMm: _parse(_speck.text)!,
      eraseCorners: _eraseCorners,
    ));
  }

  @override
  void dispose()
  {
    for (final sub in _subs)
    {
      sub.cancel();
    }
    for (final c in [_maxPdfMb, _inkThreshold, _minInkRatio, _margin, _markWidth, _markHeight, _paleThreshold, _paleDark, _palePages, _warningFrom, _warningTo, _modelFrom,
      _preamble, _operative, _stampMinWidth, _stampMinHeight, _stampMaxWidth, _stampMaxHeight, _stampEdge, _stampSideFill,
      _stampMinSides, _stampGap, _speck])
    {
      c.dispose();
    }
    super.dispose();
  }

  //проверки повторяют серверные, чтобы ошибка была видна сразу у поля

  static String? Function(String?) _int(int min, int max) => (text)
  {
    final value = int.tryParse(text?.trim() ?? '');
    return value == null || value < min || value > max ? 'целое от $min до $max' : null;
  };

  static String? Function(String?) _double(double min, double max, {bool maxExclusive = false}) => (text)
  {
    final value = _parse(text ?? '');
    final ok = value != null && value >= min && (maxExclusive ? value < max : value <= max);
    return ok ? null : 'число от ${_number(min)} до ${_number(max)}${maxExclusive ? ' (не включая)' : ''}';
  };

  String? _warningToValidator(String? text)
  {
    final error = _double(0, 100)(text);
    if (error != null) return error;
    final from = _parse(_warningFrom.text);
    return from != null && _parse(text!)! < from ? 'не меньше нижней границы' : null;
  }

  String? _modelFromValidator(String? text)
  {
    final error = _double(0, 100)(text);
    if (error != null) return error;
    final from = _parse(_warningFrom.text);
    return from != null && _parse(text!)! > from ? 'не больше «Warning от»' : null;
  }

  String? _paleThresholdValidator(String? text)
  {
    final error = _int(1, 255)(text);
    if (error != null) return error;
    final ink = int.tryParse(_inkThreshold.text.trim());
    return ink != null && int.parse(text!.trim()) > ink ? 'не больше порога чернил' : null;
  }

  ///размер рамки: минимум не больше максимума (как на сервере)
  String? Function(String?) _maxSize(TextEditingController min) => (text)
  {
    final error = _double(0, 100)(text);
    if (error != null) return error;
    final from = _parse(min.text);
    return from != null && _parse(text!)! < from ? 'не меньше минимума' : null;
  };

  ///список по одной записи на строку, пустые строки пропускаются
  Widget _listField(TextEditingController controller, String label, String help)
  {
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 6),
      child: TextFormField(
        controller: controller,
        enabled: !_saving,
        minLines: 3,
        maxLines: 8,
        decoration: InputDecoration(labelText: label, helperText: help, helperMaxLines: 3, alignLabelWithHint: true, border: const OutlineInputBorder()),
        keyboardType: TextInputType.multiline,
      ),
    );
  }

  Widget _pair(Widget left, Widget right) => Row(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [Expanded(child: left), const SizedBox(width: 12), Expanded(child: right)],
  );

  Widget _field(TextEditingController controller, String label, String help, String? Function(String?) validator, {String? suffix})
  {
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 6),
      child: TextFormField(
        controller: controller,
        enabled: !_saving,
        decoration: InputDecoration(labelText: label, helperText: help, helperMaxLines: 3, suffixText: suffix, border: const OutlineInputBorder()),
        keyboardType: const TextInputType.numberWithOptions(decimal: true),
        validator: validator,
        autovalidateMode: AutovalidateMode.onUserInteraction,
      ),
    );
  }

  @override
  bool get wantKeepAlive => true;

  @override
  Widget build(BuildContext context)
  {
    super.build(context);
    return SettingsPanelLayout(
      loaded: _loaded,
      saving: _saving,
      form: _form,
      onSave: _save,
      intro: 'Применяются со следующего документа без перезапуска сервиса и сохраняются в config.toml сервера. '
        'Готовые отчеты не пересчитываются: чтобы увидеть результат, проверьте период заново или документ повторно.',
      children: [
        const SettingsSection('Пустые страницы'),
        _field(_maxPdfMb, 'Максимум PDF, МБ', 'PDF документа больше не скачивается: проверки документа завершаются ошибкой', _int(1, 100000)),
        _field(_inkThreshold, 'Порог чернил', 'Пиксель темнее (яркость 0-255) считается текстом', _int(1, 255)),
        _field(_minInkRatio, 'Минимальная доля чернил', 'Страница пустая, если доля темных пикселей меньше (0.0002 = 0.02% площади)', _double(0, 1, maxExclusive: true)),
        _field(_margin, 'Поля страницы', 'Края, которые не учитываются: номер страницы, следы сканирования', _int(0, 49), suffix: '%'),
        Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Expanded(child: _field(_markWidth, 'Отметка: ширина', 'Все темные пиксели в рамке не больше - страница пустая (только номер). 0 - выключено', _double(0, 100), suffix: '%')),
            const SizedBox(width: 12),
            Expanded(child: _field(_markHeight, 'Отметка: высота', '', _double(0, 100), suffix: '%')),
          ],
        ),
        const SettingsSection('Плохое качество скана'),
        SwitchListTile(
          contentPadding: EdgeInsets.zero,
          title: const Text('Предупреждать о бледном скане'),
          subtitle: const Text('Текст серый, почти без темных пикселей: распознавание и поиск пустых страниц на таких ненадежны'),
          value: _paleEnabled,
          onChanged: _saving ? null : (v) => setState(() => _paleEnabled = v),
        ),
        _pair(
          _field(_paleThreshold, 'Порог темного', 'Пиксель темнее (0-255) - настоящий текст, не серый. Не больше порога чернил', _paleThresholdValidator),
          _field(_paleDark, 'Темного среди текста меньше', 'Страница бледная. Бледный скан 0-10%, таблицы тонким шрифтом 15-25%, обычный текст 60-90%', _double(0, 100), suffix: '%'),
        ),
        _field(_palePages, 'Бледных страниц не меньше', 'Документ плохого качества: отдельные бледные страницы в большом документе не считаются', _double(0, 100), suffix: '%'),
        const SettingsSection('Страницы'),
        SwitchListTile(
          contentPadding: EdgeInsets.zero,
          title: const Text('Искать повернутые страницы'),
          subtitle: const Text('Текст лежит боком или вверх ногами (альбомная таблица отсканирована боком). Каждая страница '
            'распознается Tesseract: проверка дня дольше и занимает распознавание суммаризации. '
            'Число страниц PDF против карточки проверяется всегда'),
          value: _pagesRotation,
          onChanged: _saving ? null : (v) => setState(() => _pagesRotation = v),
        ),
        const SettingsSection('Наименование'),
        SwitchListTile(
          contentPadding: EdgeInsets.zero,
          title: const Text('Проверять наименование'),
          value: _titleEnabled,
          onChanged: _saving ? null : (v) => setState(() => _titleEnabled = v),
        ),
        Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Expanded(child: _field(_warningFrom, 'Warning от', 'Совпадение ниже - failed', _double(0, 100), suffix: '%')),
            const SizedBox(width: 12),
            Expanded(child: _field(_warningTo, 'Warning до', 'Совпадение не ниже - passed', _warningToValidator, suffix: '%')),
          ],
        ),
        SwitchListTile(
          contentPadding: EdgeInsets.zero,
          title: const Text('Второе мнение модели'),
          subtitle: const Text('Warning решает модель по изображению первой страницы: совпадает - passed, не совпадает - failed'),
          value: _secondOpinion,
          onChanged: _saving ? null : (v) => setState(() => _secondOpinion = v),
        ),
        _field(_modelFrom, 'Модели в зоне наименования от',
          'Совпадение в зоне наименования ниже «Warning от», но не ниже этого - тоже на мнение модели '
          '(Tesseract потерял строку, вклеил штамп). Равно «Warning от» - выключено', _modelFromValidator, suffix: '%'),
        const SettingsSection('Зона наименования'),
        const Padding(
          padding: EdgeInsets.only(bottom: 6),
          child: Text('Наименование ищется вверху страницы: до преамбулы и постановляющей части. Ниже его почти дословно '
            'повторяют пункт 1 и ссылки на другие акты. Границ на странице нет (законы, договоры) - поиск по всей странице.'),
        ),
        _listField(_preamble, 'Начало преамбулы', 'По одному на строку. Строка страницы, начинающаяся так (с учетом регистра), - конец зоны'),
        _listField(_operative, 'Постановляющая часть', 'По одному слову на строку, без учета регистра, разрядки и переносов'),
        const SettingsSection('Очистка первой страницы'),
        _field(_speck, 'Убирать пыль скана до', 'Точки на зашумленных сканах Tesseract читает как «. -. |» внутри строк. '
          'Точка текста ~0.5 мм. 0 - не убирать', _double(0, 2), suffix: 'мм'),
        SwitchListTile(
          contentPadding: EdgeInsets.zero,
          title: const Text('Убирать уголки вокруг наименования'),
          subtitle: const Text('Пара уголков ┌ ┐ на одной высоте: Tesseract читает их как буквы внутри наименования'),
          value: _eraseCorners,
          onChanged: _saving ? null : (v) => setState(() => _eraseCorners = v),
        ),
        SwitchListTile(
          contentPadding: EdgeInsets.zero,
          title: const Text('Вырезать штампы в рамке'),
          subtitle: const Text('Перед распознаванием первой страницы для сравнения наименования: иначе строки штампа '
            'склеиваются со строками наименования. Текст для суммаризации не меняется'),
          value: _stampsEnabled,
          onChanged: _saving ? null : (v) => setState(() => _stampsEnabled = v),
        ),
        _pair(
          _field(_stampMinWidth, 'Рамка: ширина от', 'Меньше - подчеркивание или рамка буквы', _double(0, 100), suffix: '%'),
          _field(_stampMinHeight, 'Рамка: высота от', '% высоты страницы', _double(0, 100), suffix: '%'),
        ),
        _pair(
          _field(_stampMaxWidth, 'Рамка: ширина до', 'Больше - рамка бланка, не штамп', _maxSize(_stampMinWidth), suffix: '%'),
          _field(_stampMaxHeight, 'Рамка: высота до', '', _maxSize(_stampMinHeight), suffix: '%'),
        ),
        _pair(
          _field(_stampEdge, 'Пиксели у краев', 'У рамки почти все, у таблицы (внутренние линии) меньше', _double(0, 100), suffix: '%'),
          _field(_stampSideFill, 'Заполнение стороны', 'Сторона есть, если заполнена не меньше', _double(0, 100), suffix: '%'),
        ),
        _pair(
          _field(_stampMinSides, 'Сторон не меньше', '3 - верх штампа бывает оборван', _int(1, 4)),
          _field(_stampGap, 'Закрывать разрывы до', 'Тонкая рамка на скане - пунктир. 0 - не закрывать', _double(0, 5), suffix: 'мм'),
        ),
      ],
    );
  }
}
