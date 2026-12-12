import 'package:api_client/src/bindings/bindings.dart';
import 'package:api_client/src/controls/prompts_dialog.dart';
import 'package:api_client/src/controls/signatories_dialog.dart';
import 'package:api_client/src/services.dart';
import 'package:flutter/material.dart';
import 'package:intl/intl.dart';

class DocumentsList extends StatefulWidget 
{
  const DocumentsList({super.key, });
  
  @override
  State<DocumentsList> createState() => _DocumentsListState();
}

class _DocumentsListState extends State<DocumentsList> 
{
  final formatter = DateFormat("dd.MM.yyyy");
  final dateTimeFormatter = DateFormat("dd.MM.yyyy HH:mm");
  //late ValueNotifier<TitleNotifier> _title;
  @override
  void initState() 
  {
    super.initState();
    //_title = ValueNotifier(TitleNotifier(overall: 0, ready: 0, unloaded: 0));
  }

  @override
  void dispose()
  {
    //_title.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) 
  {
    return ListenableBuilder(
      listenable: context.appServices.documentsService.provider,
      builder: (_, _)
      {
        final documents = context.appServices.documentsService.provider.documents;
        if(context.appServices.documentsService.provider.selectedDate == null)
        {
          return SizedBox.shrink();
        }
        else
        {
          return Card(
            margin: const EdgeInsets.all(8.0),
            elevation: 2,
            child: Column(
            children: [
              _titleWidget(context),
              Divider(
            color: Theme.of(context).colorScheme.primary,     
            thickness: 2,          
            indent: 20,              
            endIndent: 20,          
            height: 4,
          ),
              Expanded(child: ListView.builder(
            itemCount: documents.length,
            padding: const EdgeInsets.only(left: 3, right: 3, bottom: 4),
            
            itemBuilder: (context, index) 
            {
              var document = documents[index];
                return Material( 
                  elevation: 2.0,
                  color: context.appServices.documentsService.provider.getIsSelected(document) ? 
                    Theme.of(context).colorScheme.secondaryContainer : 
                    Theme.of(context).colorScheme.surfaceContainerLow,
                  shape: RoundedRectangleBorder(
                      borderRadius: BorderRadius.circular(4.0),
                      side: BorderSide(color:  Theme.of(context).colorScheme.tertiaryFixed, width: 1.0),
                    ),
                  child:  InkWell(
                    onTap: () => context.appServices.documentsService.selectDocument(document),
                    child:  ListTile(
                      key: ValueKey(document.docId),
                      leading: _statusIcon(document),
                      trailing: _checkedIcon(document),
                      subtitle: Text(document.eoNumber),
                      title: Text(document.complexName,
                            style: TextStyle(fontSize: 14),
                            softWrap: true, // Включает перенос слов (true по умолчанию)
                            maxLines: 5,    // Максимальное количество строк (опционально)
                            overflow: TextOverflow.ellipsis),
                    
                    )
                  )
                );
              //});
            },
          )
          ),
            ],
          ),
          );
        }
      }
      );
  }

  Widget? _statusIcon(Document doc)
  {
    switch (doc.status)
    {
      case DocumentStatus.done:
        return null;
      case DocumentStatus.failed:
        return Tooltip(
          message: 'Ошибка обработки (попыток: ${doc.attempts}): ${doc.error ?? ''}',
          child: Icon(Icons.error_outline, color: Colors.red,),
        );
      case DocumentStatus.skipped:
        return Tooltip(
          message: 'Не обработан: ${doc.error ?? ''}',
          child: Icon(Icons.block, color: Colors.orange,),
        );
    }
  }

  Widget _checkedIcon(Document doc)
  {
    if(doc.checkedTime != null)
    {
      return Tooltip(
        message: 'Проверено ${dateTimeFormatter.format(DateTime.parse(doc.checkedTime!))}',
        child: Icon(Icons.check_circle, color: Colors.green,),
      );
    }
    else
    {
      return Tooltip(
        message: 'Не проверено',
        child: Icon(Icons.check_circle_outline, color: Colors.grey,),
      );
    }
  }
  Widget _titleWidget(BuildContext context) 
  {
    final provider = context.appServices.documentsService.provider;
    final selectedDate = provider.selectedDate;
    final overall = provider.title.count;
    final checked = provider.title.ready;
    if (selectedDate != null)
    {
      var date = formatter.format(selectedDate);
      return Row(
        mainAxisAlignment: MainAxisAlignment.center,
        crossAxisAlignment: CrossAxisAlignment.center,
        mainAxisSize: MainAxisSize.min,
        children: [
          IconButton(onPressed: () => context.appServices.eventBus.calendarEvents.previousDate(), icon: const Icon(Icons.arrow_back_ios)),
          Expanded( 
            child: ListTile(
              leading: Icon(Icons.document_scanner_rounded),
              title: Text('Список документов за $date'),
              subtitle: Text('Процесс: $checked/$overall'),
              trailing: Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  _sortButton(context),
                  IconButton(
                    tooltip: 'Подписанты для суммаризации',
                    icon: const Icon(Icons.account_balance),
                    onPressed: () => showSignatoriesDialog(context),
                  ),
                  IconButton(
                    tooltip: 'Промпты суммаризации',
                    icon: const Icon(Icons.edit_note),
                    onPressed: () => showPromptsDialog(context),
                  ),
                ],
              ),
              )
          ),
          IconButton(onPressed: () => context.appServices.eventBus.calendarEvents.nextDate(), icon: const Icon(Icons.arrow_forward_ios)),
        ],
      );
    }
    else
    {
      return SizedBox.shrink();
    }
    
  }

  static const _sortNames = {
    DocumentsSort.none: 'Без сортировки',
    DocumentsSort.authority: 'По принявшему органу',
    DocumentsSort.date: 'По дате документа',
  };

  ///Способ сортировки, повторный выбор того же способа меняет направление. Выбор сохраняется в config.toml клиента
  Widget _sortButton(BuildContext context)
  {
    final provider = context.appServices.documentsService.provider;
    final sort = provider.sort;
    final directionIcon = provider.descending ? Icons.arrow_downward : Icons.arrow_upward;
    final direction = provider.descending ? ', по убыванию' : ', по возрастанию';
    return PopupMenuButton<DocumentsSort>(
      tooltip: 'Сортировка: ${_sortNames[sort]!.toLowerCase()}${sort == DocumentsSort.none ? '' : direction}',
      icon: Badge(
        isLabelVisible: sort != DocumentsSort.none,
        backgroundColor: Colors.transparent,
        offset: const Offset(6, 6),
        label: Icon(directionIcon, size: 14, color: Theme.of(context).colorScheme.primary),
        child: const Icon(Icons.sort),
      ),
      onSelected: (value) => context.appServices.uiSettingsService.setDocumentsSort(value),
      itemBuilder: (_) => [
        for (final entry in _sortNames.entries)
          PopupMenuItem(
            value: entry.key,
            child: ListTile(
              dense: true,
              contentPadding: EdgeInsets.zero,
              leading: Icon(entry.key == sort ? Icons.check : null),
              title: Text(entry.value),
              trailing: entry.key == sort && sort != DocumentsSort.none ? Icon(directionIcon, size: 18) : null,
              subtitle: entry.key == sort && sort != DocumentsSort.none ? const Text('еще раз - сменить направление') : null,
            ),
          ),
      ],
    );
  }
}
