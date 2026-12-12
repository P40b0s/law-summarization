import 'dart:async';
import 'package:api_client/src/bindings/signals/signals.dart';
import 'package:api_client/src/services.dart';
import 'package:flutter/material.dart';

///Подбираемые параметры проверок: применяются на сервере без перезапуска и сохраняются в config.toml
Future<void> showCheckerSettings(BuildContext context) =>
  showDialog(context: context, barrierDismissible: false, builder: (_) => const _SettingsDialog());

class _SettingsDialog extends StatefulWidget
{
  const _SettingsDialog();
  @override
  State<_SettingsDialog> createState() => _SettingsDialogState();
}

class _SettingsDialogState extends State<_SettingsDialog>
{
  final _form = GlobalKey<FormState>();
  final List<StreamSubscription> _subs = [];
  final _maxPdfMb = TextEditingController();
  final _inkThreshold = TextEditingController();
  final _minInkRatio = TextEditingController();
  final _margin = TextEditingController();
  final _markWidth = TextEditingController();
  final _markHeight = TextEditingController();
  final _warningFrom = TextEditingController();
  final _warningTo = TextEditingController();
  bool _titleEnabled = true;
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
      Navigator.pop(context);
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
      _warningFrom.text = _number(s.warningFrom * 100);
      _warningTo.text = _number(s.warningTo * 100);
      _titleEnabled = s.titleEnabled;
      _secondOpinion = s.modelSecondOpinion;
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
      titleEnabled: _titleEnabled,
      warningFrom: _parse(_warningFrom.text)! / 100,
      warningTo: _parse(_warningTo.text)! / 100,
      modelSecondOpinion: _secondOpinion,
    ));
  }

  @override
  void dispose()
  {
    for (final sub in _subs)
    {
      sub.cancel();
    }
    for (final c in [_maxPdfMb, _inkThreshold, _minInkRatio, _margin, _markWidth, _markHeight, _warningFrom, _warningTo])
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

  Widget _section(String title)
  {
    return Padding(
      padding: const EdgeInsets.only(top: 16, bottom: 4),
      child: Text(title, style: Theme.of(context).textTheme.titleMedium?.copyWith(fontWeight: FontWeight.w600)),
    );
  }

  @override
  Widget build(BuildContext context)
  {
    return AlertDialog(
      title: const Text('Параметры проверок'),
      content: SizedBox(
        width: 560,
        child: !_loaded
          ? const SizedBox(height: 120, child: Center(child: CircularProgressIndicator()))
          : Form(
              key: _form,
              child: SingleChildScrollView(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    const Text('Применяются со следующего документа без перезапуска сервиса и сохраняются в config.toml. '
                      'Готовые отчеты не пересчитываются: чтобы увидеть результат, проверьте период заново или документ повторно.'),
                    _section('Пустые страницы'),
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
                    _section('Наименование'),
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
                  ],
                ),
              ),
            ),
      ),
      actions: [
        TextButton(onPressed: _saving ? null : () => Navigator.pop(context), child: const Text('Отмена')),
        FilledButton.icon(
          icon: _saving
            ? const SizedBox(width: 16, height: 16, child: CircularProgressIndicator(strokeWidth: 2))
            : const Icon(Icons.save),
          label: const Text('Сохранить'),
          onPressed: _loaded && !_saving ? _save : null,
        ),
      ],
    );
  }
}
