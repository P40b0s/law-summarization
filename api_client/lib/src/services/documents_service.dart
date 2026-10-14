import 'dart:async';
import 'package:api_client/src/bindings/signals/signals.dart';
import 'package:api_client/src/events/documents_events.dart';
import 'package:api_client/src/providers/documents_provider.dart';
import 'package:api_client/src/services.dart';
import 'package:api_client/src/services/error_service.dart';
import 'package:intl/intl.dart';
import 'package:rinf/rinf.dart';

class DocumentsService 
{
  final DocumentsListProvider provider = DocumentsListProvider();
  final ErrorService _errorService;
  final EventBus _eventBus;
  late final StreamSubscription _sub;
  late final StreamSubscription _onDocumentsRequestEventSubscription;
  late final StreamSubscription _updatedSub;
  late final StreamSubscription _updateFailedSub;
  late final StreamSubscription _dateUpdatedSub;
  final _formatter = DateFormat("yyyy-MM-dd");
  DocumentsService({required this._eventBus, required this._errorService}) 
  {
    _sub = DocumentPublicationDateResponse.rustSignalStream.listen((pack) => _onResponse(pack), onError: (error) 
    {
      provider.setLoading(false);
    });
    _onDocumentsRequestEventSubscription = _eventBus.documentEvents.requestDocumentsForDateEvent.listen(_onDocumentsRequestEvent);
    _updatedSub = DocumentUpdated.rustSignalStream.listen((pack) => _onDocumentUpdated(pack.message.document));
    _updateFailedSub = DocumentUpdateFailed.rustSignalStream.listen((pack) => provider.setSaving(pack.message.docId, false));
    _dateUpdatedSub = CalendarDateUpdated.rustSignalStream.listen((pack) => _onCalendarDateUpdated(pack.message.date));
  }

  void _onDocumentsRequestEvent(RequestDocumentsForDateEvent event)
  {
    getDocumentsForDate(event.date);
  }
  
  void getDocumentsForDate(DateTime date) 
  {
    provider.setLoading(true);
    DocumentPublicationDateRequest(
      publicationDate: _formatter.format(date),
    ).sendSignalToRust();
  }

  ///Сервер добавил документ за дату - если она открыта, перезагружаем список (выбранный документ сохранится)
  void _onCalendarDateUpdated(String date)
  {
    final selected = provider.selectedDate;
    if (selected != null && _formatter.format(selected) == date)
    {
      getDocumentsForDate(selected);
    }
  }
  
  ///Отправляет документ на сервер, список обновится только после подтверждения сохранения ([_onDocumentUpdated]).
  ///При ошибке список остается в состоянии сервера, а правки остаются в форме для повторной попытки
  void saveDocument(Document doc) 
  {
    provider.setSaving(doc.docId, true);
    UpdateDocumentRequest(document: doc).sendSignalToRust();
  }

  void _onDocumentUpdated(Document doc)
  {
    provider.setSaving(doc.docId, false);
    //дата могла смениться пока шел запрос, тогда документ не относится к текущему списку
    if (provider.documents.any((d) => d.docId == doc.docId))
    {
      provider.upsert(doc);
    }
    _eventBus.documentEvents.documentSaved(doc);
  }
  
  void selectDocument(Document doc) 
  {
    provider.select(doc.docId);
    _eventBus.documentEvents.documentSelected(doc);
  }
  //Stream<DocSavedEvent> get docSavedEvents => _events.documentEvents.docSavedEvents;
  //Stream<DocSelectedEvent> get docSelectedEvents => _events.documentEvents.docSelectedEvents;
  
  void _onResponse(RustSignalPack<DocumentPublicationDateResponse> pack) 
  {
    var date = DateTime.tryParse(pack.message.selectedDate);
    if (date == null)
    {
      _errorService.spawnError('Ошибка формата даты: ${pack.message.selectedDate}');
    }
    else
    {
      provider.setData(pack.message.documents, date);
    }
  }
  
  Future<void> dispose() async 
  {
    await _sub.cancel();
    await _updatedSub.cancel();
    await _updateFailedSub.cancel();
    await _dateUpdatedSub.cancel();
    provider.dispose();
    _onDocumentsRequestEventSubscription.cancel();
  }
}