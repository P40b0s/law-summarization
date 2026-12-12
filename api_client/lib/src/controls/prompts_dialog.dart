import 'dart:async';
import 'package:api_client/src/bindings/signals/signals.dart';
import 'package:api_client/src/services.dart';
import 'package:flutter/material.dart';

///Промпты суммаризации (`[prompts]` config.toml сервера): применяются на сервере со следующего запроса к модели
///без перезапуска и сохраняются в config.toml
Future<void> showPromptsDialog(BuildContext context) =>
  showDialog(context: context, barrierDismissible: false, builder: (_) => const _PromptsDialog());

///Подстановки `fragment`, как на сервере (`shared/src/prompts.rs`)
const fragmentPlaceholders = ['document', 'first_page', 'last_page', 'pages'];
final _placeholder = RegExp(r'\{([^{}]*)\}');

///Ошибка промпта или null: проверки повторяют серверные
String? validatePrompt(String key, String text)
{
  if (text.trim().isEmpty)
  {
    return key == 'style' || key == 'ocr_note' ? null : 'обязательный промпт';
  }
  if (key == 'fragment')
  {
    final unknown = _placeholder.allMatches(text).map((m) => m[1]!).where((name) => !fragmentPlaceholders.contains(name)).toSet();
    if (unknown.isNotEmpty)
    {
      return 'неизвестная подстановка ${unknown.map((n) => '{$n}').join(', ')}';
    }
  }
  return null;
}

class _Field
{
  final String key;
  final String label;
  final String help;
  final controller = TextEditingController();
  String fallback = '';
  _Field(this.key, this.label, this.help);
}

class _PromptsDialog extends StatefulWidget
{
  const _PromptsDialog();
  @override
  State<_PromptsDialog> createState() => _PromptsDialogState();
}

class _PromptsDialogState extends State<_PromptsDialog>
{
  final _form = GlobalKey<FormState>();
  final List<StreamSubscription> _subs = [];
  final _fields = [
    _Field('summary', 'Краткое содержание', 'Инструкция итогового краткого содержания. Реквизиты документа («начни дословно со слов …»), '
      'наименование и текст добавляет сервис'),
    _Field('style', 'Требования к изложению', 'Добавляется к краткому содержанию, пересказу фрагмента и объединению пересказов. Пусто - выключено'),
    _Field('ocr_note', 'Примечание о распознавании', 'К краткому содержанию и пересказу фрагмента: текст получен Tesseract, в нем бывает мусор. Пусто - выключено'),
    _Field('fragment', 'Пересказ фрагмента', 'Большой документ пересказывается частями. Подстановки: {document} - реквизиты, '
      '{first_page}, {last_page} - страницы фрагмента, {pages} - всего страниц'),
    _Field('combine', 'Объединение пересказов', 'Когда пересказы всех фрагментов вместе не помещаются в контекст модели'),
    _Field('from_fragments', 'Краткое содержание по пересказам', 'Добавляется после инструкции краткого содержания, когда документ пересказан частями'),
    _Field('ocr', 'Распознавание страницы моделью', 'Подстраховка Tesseract: страница, с которой он не справился, распознается моделью по изображению'),
  ];
  bool _loaded = false;
  bool _saving = false;

  @override
  void initState()
  {
    super.initState();
    _subs.add(PromptsResponse.rustSignalStream.listen((pack) => _onPrompts(pack.message)));
    //отказ сервера приходит общей ошибкой (ее показывает тост), окно остается открытым для исправления
    _subs.add(ErrorSignal.rustSignalStream.listen((_) { if (mounted && _saving) setState(() => _saving = false); }));
    PromptsRequest().sendSignalToRust();
  }

  static Map<String, String> _map(Prompts p) => {
    'summary': p.summary, 'style': p.style, 'ocr_note': p.ocrNote, 'fragment': p.fragment,
    'combine': p.combine, 'from_fragments': p.fromFragments, 'ocr': p.ocr,
  };

  void _onPrompts(PromptsResponse response)
  {
    if (!mounted) return;
    if (response.saved)
    {
      context.appServices.errorService.spawnError('Промпты суммаризации сохранены, применяются со следующего запроса к модели',
        severity: ErrorSeverity.success);
      Navigator.pop(context);
      return;
    }
    final values = _map(response.prompts);
    final defaults = _map(response.defaults);
    setState(()
    {
      for (final field in _fields)
      {
        field.controller.text = values[field.key]!;
        field.fallback = defaults[field.key]!;
      }
      _loaded = true;
    });
  }

  void _save()
  {
    if (!_form.currentState!.validate()) return;
    setState(() => _saving = true);
    final v = {for (final f in _fields) f.key: f.controller.text.trim()};
    SavePromptsRequest(prompts: Prompts(
      summary: v['summary']!,
      style: v['style']!,
      ocrNote: v['ocr_note']!,
      fragment: v['fragment']!,
      combine: v['combine']!,
      fromFragments: v['from_fragments']!,
      ocr: v['ocr']!,
    )).sendSignalToRust();
  }

  @override
  void dispose()
  {
    for (final sub in _subs)
    {
      sub.cancel();
    }
    for (final field in _fields)
    {
      field.controller.dispose();
    }
    super.dispose();
  }

  Widget _field(_Field field)
  {
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 8),
      child: ListenableBuilder(
        listenable: field.controller,
        builder: (_, _)
        {
          final changed = field.controller.text.trim() != field.fallback;
          return TextFormField(
            controller: field.controller,
            enabled: !_saving,
            minLines: 2,
            maxLines: 8,
            keyboardType: TextInputType.multiline,
            decoration: InputDecoration(
              labelText: changed ? '${field.label} (изменен)' : field.label,
              helperText: field.help,
              helperMaxLines: 3,
              border: const OutlineInputBorder(),
              suffixIcon: IconButton(
                tooltip: 'Вернуть значение по умолчанию',
                icon: const Icon(Icons.settings_backup_restore),
                onPressed: changed && !_saving ? () => field.controller.text = field.fallback : null,
              ),
            ),
            validator: (text) => validatePrompt(field.key, text ?? ''),
            autovalidateMode: AutovalidateMode.onUserInteraction,
          );
        },
      ),
    );
  }

  @override
  Widget build(BuildContext context)
  {
    return AlertDialog(
      title: const Text('Промпты суммаризации'),
      content: SizedBox(
        width: 760,
        child: !_loaded
          ? const SizedBox(height: 120, child: Center(child: CircularProgressIndicator()))
          : Form(
              key: _form,
              child: SingleChildScrollView(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    const Text('Применяются со следующего запроса к модели без перезапуска сервиса и сохраняются в config.toml сервера '
                      '(промпт, равный значению по умолчанию, из файла удаляется). Готовые краткие содержания не пересчитываются.'),
                    for (final field in _fields) _field(field),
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
