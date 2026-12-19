import 'dart:async';
import 'package:api_client/src/bindings/signals/signals.dart';
import 'package:api_client/src/services.dart';
import 'package:flutter/material.dart';

///Подписанты, документы которых суммаризируются ([checks] = false: применяются без перезапуска, сразу проверяются
///прошедшие `retro_days` дней) или проверяются ([checks] = true: пусто - все документы дня, со следующего прогона;
///галочка «не проверять выбранных» - проверяются все, кроме выбранных). Сохраняются в config.toml
Future<void> showSignatoriesDialog(BuildContext context, {bool checks = false}) =>
  showDialog(context: context, barrierDismissible: false, builder: (_) => _SignatoriesDialog(checks: checks));

///Подписант в редактировании: пустые виды - все виды документов
class _Edit
{
  final String id;
  final String name;
  List<NamedItem> types;
  _Edit(this.id, this.name, this.types);
}

class _SignatoriesDialog extends StatefulWidget
{
  final bool checks;
  const _SignatoriesDialog({required this.checks});
  @override
  State<_SignatoriesDialog> createState() => _SignatoriesDialogState();
}

class _SignatoriesDialogState extends State<_SignatoriesDialog>
{
  final List<StreamSubscription> _subs = [];
  List<_Edit> _items = [];
  ///только у проверок: документы выбранных подписантов не проверяются
  bool _exclude = false;
  bool _loaded = false;
  bool _saving = false;
  bool _changed = false;

  @override
  void initState()
  {
    super.initState();
    _subs.add(SignatoriesResponse.rustSignalStream.listen((pack)
    {
      if (pack.message.checks == widget.checks) _onSignatories(pack.message);
    }));
    //отказ сервера приходит общей ошибкой (ее показывает тост), окно остается открытым
    _subs.add(ErrorSignal.rustSignalStream.listen((_) { if (mounted && _saving) setState(() => _saving = false); }));
    SignatoriesRequest(checks: widget.checks).sendSignalToRust();
  }

  void _onSignatories(SignatoriesResponse response)
  {
    if (!mounted) return;
    if (response.saved)
    {
      context.appServices.errorService.spawnError(
        widget.checks
          ? (response.signatories.isEmpty
              ? 'Подписанты проверок сброшены: проверяются все документы дня'
              : response.exclude
                ? 'Исключенные подписанты сохранены (${response.signatories.length}), применятся со следующего прогона'
                : 'Подписанты проверок сохранены (${response.signatories.length}), применятся со следующего прогона')
          : 'Подписанты сохранены (${response.signatories.length}), документы за прошедшие дни проверяются',
        severity: ErrorSeverity.success);
      Navigator.pop(context);
      return;
    }
    setState(()
    {
      _items = [for (final s in response.signatories) _Edit(s.id, s.name, [...s.documentTypes])];
      _exclude = response.exclude;
      _loaded = true;
    });
  }

  @override
  void dispose()
  {
    for (final sub in _subs)
    {
      sub.cancel();
    }
    super.dispose();
  }

  Future<void> _add() async
  {
    final picked = await showDialog<NamedItem>(
      context: context,
      builder: (_) => _DirectoryDialog(exclude: {for (final i in _items) i.id}),
    );
    if (picked == null || !mounted) return;
    setState(()
    {
      _items.add(_Edit(picked.id, picked.name, []));
      _changed = true;
    });
  }

  Future<void> _editTypes(_Edit item) async
  {
    final types = await showDialog<List<NamedItem>>(
      context: context,
      builder: (_) => _TypesDialog(signatory: item),
    );
    if (types == null || !mounted) return;
    setState(()
    {
      item.types = types;
      _changed = true;
    });
  }

  void _save()
  {
    setState(() => _saving = true);
    SaveSignatoriesRequest(checks: widget.checks, exclude: widget.checks && _exclude, signatories: [
      for (final i in _items) Signatory(id: i.id, name: i.name, documentTypes: i.types),
    ]).sendSignalToRust();
  }

  @override
  Widget build(BuildContext context)
  {
    final scheme = Theme.of(context).colorScheme;
    return AlertDialog(
      title: Text(widget.checks ? 'Подписанты для проверок' : 'Подписанты для суммаризации'),
      content: SizedBox(
        width: 720,
        height: 560,
        child: !_loaded
          ? const Center(child: CircularProgressIndicator())
          : Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(widget.checks
                  ? (_exclude
                      ? 'Документы этих подписантов не проверяются, проверяются все остальные документы дня. '
                        'Пустой список - все документы дня (~800-1100, включая региональные). '
                        'Применяется со следующего прогона, на суммаризацию не влияет.'
                      : 'Проверяются документы этих подписантов. Пустой список - все документы дня (~800-1100, включая региональные). '
                        'Применяется со следующего прогона, на суммаризацию не влияет.')
                  : 'Обрабатываются документы этих подписантов. Изменения применяются без перезапуска, '
                    'документы за прошедшие дни (processing.retro_days) проверяются сразу после сохранения. '
                    'На проверки документов не влияет, у них свой список.'),
                if (widget.checks)
                  CheckboxListTile(
                    contentPadding: EdgeInsets.zero,
                    controlAffinity: ListTileControlAffinity.leading,
                    value: _exclude,
                    title: const Text('Не проверять выбранных'),
                    subtitle: const Text('Документы выбранных подписантов (видов документов) игнорируются при проверке'),
                    onChanged: _saving ? null : (v) => setState(()
                    {
                      _exclude = v ?? false;
                      _changed = true;
                    }),
                  ),
                const SizedBox(height: 12),
                Expanded(
                  child: _items.isEmpty
                    ? Center(child: Text(widget.checks ? 'Список пуст - проверяются все документы дня' : 'Нет подписантов - нечего обрабатывать'))
                    : ListView.separated(
                        itemCount: _items.length,
                        separatorBuilder: (_, _) => const Divider(height: 1),
                        itemBuilder: (context, index)
                        {
                          final item = _items[index];
                          return ListTile(
                            title: Text(item.name.isEmpty ? '${item.id} (нет в справочнике)' : item.name, style: const TextStyle(fontSize: 16)),
                            subtitle: Padding(
                              padding: const EdgeInsets.only(top: 4),
                              child: item.types.isEmpty
                                ? Text(widget.checks && _exclude ? 'Не проверяются все виды документов' : 'Все виды документов',
                                    style: TextStyle(color: scheme.onSurfaceVariant))
                                : Wrap(
                                    spacing: 4,
                                    runSpacing: 4,
                                    children: [
                                      for (final t in item.types)
                                        Chip(label: Text(t.name.isEmpty ? t.id : t.name), visualDensity: VisualDensity.compact),
                                    ],
                                  ),
                            ),
                            trailing: Row(
                              mainAxisSize: MainAxisSize.min,
                              children: [
                                IconButton(
                                  tooltip: 'Виды документов',
                                  icon: const Icon(Icons.filter_list),
                                  onPressed: _saving ? null : () => _editTypes(item),
                                ),
                                IconButton(
                                  tooltip: 'Убрать подписанта',
                                  icon: const Icon(Icons.delete_outline),
                                  onPressed: _saving ? null : () => setState(()
                                  {
                                    _items.removeAt(index);
                                    _changed = true;
                                  }),
                                ),
                              ],
                            ),
                          );
                        },
                      ),
                ),
              ],
            ),
      ),
      actions: [
        TextButton.icon(
          icon: const Icon(Icons.add),
          label: const Text('Добавить подписанта'),
          onPressed: _loaded && !_saving ? _add : null,
        ),
        TextButton(onPressed: _saving ? null : () => Navigator.pop(context), child: const Text('Отмена')),
        FilledButton.icon(
          icon: _saving
            ? const SizedBox(width: 16, height: 16, child: CircularProgressIndicator(strokeWidth: 2))
            : const Icon(Icons.save),
          label: const Text('Сохранить'),
          //у суммаризации пустой список - нечего обрабатывать, у проверок - все документы
          onPressed: _loaded && !_saving && _changed && (widget.checks || _items.isNotEmpty) ? _save : null,
        ),
      ],
    );
  }
}

///Справочник подписантов портала с поиском по наименованию
class _DirectoryDialog extends StatefulWidget
{
  final Set<String> exclude;
  const _DirectoryDialog({required this.exclude});
  @override
  State<_DirectoryDialog> createState() => _DirectoryDialogState();
}

class _DirectoryDialogState extends State<_DirectoryDialog>
{
  late final StreamSubscription _sub;
  List<NamedItem>? _all;
  String _query = '';

  @override
  void initState()
  {
    super.initState();
    _sub = SignatoryDirectoryResponse.rustSignalStream.listen((pack)
    {
      if (mounted) setState(() => _all = pack.message.items);
    });
    SignatoryDirectoryRequest().sendSignalToRust();
  }

  @override
  void dispose()
  {
    _sub.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context)
  {
    final all = _all;
    //все слова запроса в любом порядке: «минфин калм» не найдет, «министерство калмыкия» - найдет
    final words = _query.toLowerCase().split(RegExp(r'\s+')).where((w) => w.isNotEmpty).toList();
    final found = all?.where((i) => !widget.exclude.contains(i.id))
      .where((i) { final name = i.name.toLowerCase(); return words.every(name.contains); })
      .toList();
    return AlertDialog(
      title: const Text('Добавить подписанта'),
      content: SizedBox(
        width: 640,
        height: 520,
        child: Column(
          children: [
            TextField(
              autofocus: true,
              decoration: const InputDecoration(prefixIcon: Icon(Icons.search), hintText: 'Наименование подписанта', border: OutlineInputBorder()),
              onChanged: (v) => setState(() => _query = v),
            ),
            const SizedBox(height: 8),
            Expanded(
              child: found == null
                ? const Center(child: CircularProgressIndicator())
                : found.isEmpty
                  ? const Center(child: Text('Не найдено'))
                  : ListView.builder(
                      itemCount: found.length,
                      itemBuilder: (context, index) => ListTile(
                        dense: true,
                        title: Text(found[index].name, style: const TextStyle(fontSize: 15)),
                        onTap: () => Navigator.pop(context, found[index]),
                      ),
                    ),
            ),
          ],
        ),
      ),
      actions: [TextButton(onPressed: () => Navigator.pop(context), child: const Text('Отмена'))],
    );
  }
}

///Виды документов подписанта: ни одного не отмечено - все виды
class _TypesDialog extends StatefulWidget
{
  final _Edit signatory;
  const _TypesDialog({required this.signatory});
  @override
  State<_TypesDialog> createState() => _TypesDialogState();
}

class _TypesDialogState extends State<_TypesDialog>
{
  late final StreamSubscription _sub;
  List<NamedItem>? _types;
  late final Set<String> _selected = {for (final t in widget.signatory.types) t.id};

  @override
  void initState()
  {
    super.initState();
    _sub = DocumentTypesResponse.rustSignalStream.listen((pack)
    {
      if (mounted && pack.message.signatoryId == widget.signatory.id) setState(() => _types = pack.message.items);
    });
    DocumentTypesRequest(signatoryId: widget.signatory.id).sendSignalToRust();
  }

  @override
  void dispose()
  {
    _sub.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context)
  {
    final types = _types;
    return AlertDialog(
      title: Text(widget.signatory.name.isEmpty ? 'Виды документов' : 'Виды документов: ${widget.signatory.name}'),
      content: SizedBox(
        width: 560,
        height: 480,
        child: types == null
          ? const Center(child: CircularProgressIndicator())
          : Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(_selected.isEmpty ? 'Ничего не отмечено - обрабатываются все виды документов' : 'Обрабатываются только отмеченные виды'),
                const SizedBox(height: 8),
                Expanded(
                  child: ListView(
                    children: [
                      for (final t in types)
                        CheckboxListTile(
                          dense: true,
                          value: _selected.contains(t.id),
                          title: Text(t.name, style: const TextStyle(fontSize: 15)),
                          onChanged: (v) => setState(() => v == true ? _selected.add(t.id) : _selected.remove(t.id)),
                        ),
                    ],
                  ),
                ),
              ],
            ),
      ),
      actions: [
        TextButton(onPressed: types == null ? null : () => setState(_selected.clear), child: const Text('Все виды')),
        TextButton(onPressed: () => Navigator.pop(context), child: const Text('Отмена')),
        FilledButton(
          onPressed: types == null ? null : () => Navigator.pop(context, [for (final t in types) if (_selected.contains(t.id)) t]),
          child: const Text('Готово'),
        ),
      ],
    );
  }
}
