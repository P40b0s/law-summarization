import 'dart:async';
import 'dart:ui' show Rect;
import 'package:api_client/src/bindings/signals/signals.dart';
import 'package:api_client/src/events/documents_events.dart';
import 'package:api_client/src/providers/image_provider.dart';
import 'package:api_client/src/services.dart';
import 'package:api_client/src/services/error_service.dart';
import 'package:rinf/rinf.dart';

class ImageViewerService 
{
  final ErrorService _errorService;
  final EventBus _eventBus;
  final ImageProvider provider = ImageProvider();
  late final StreamSubscription _sub;
  StreamSubscription? _documentSelectedEventSub;
  StreamSubscription? _dateSelectedEventSub;
  ///последняя запрошенная страница: ответы приходят всем просмотрщикам, чужие и устаревшие пропускаются
  int? _requestedPage;
  ///[followDocuments] - показывать документ, выбранный на вкладке суммаризации; иначе документ открывается [openDocument]
  ImageViewerService({required this._eventBus, required this._errorService, bool followDocuments = true}) 
  {
    _sub = PageResponse.rustSignalStream.listen((pack) => _onResponse(pack));
    if (followDocuments)
    {
      _documentSelectedEventSub = _eventBus.documentEvents.docSelectedEvent.listen(_onDocumentSelectedEvent);
      _dateSelectedEventSub = _eventBus.calendarEvents.selectDateEvent.listen(_onDateSelectedEvent);
    }
  }
  
  void _onResponse(RustSignalPack<PageResponse> signal)
  {
    //страница от ранее выбранного документа или другого просмотрщика
    if (signal.message.docId != provider.docId || signal.message.pageNumber != _requestedPage) return;
    int pageNum = signal.message.pageNumber;
    provider.changePage(pageNum, signal.binary);
  }
  void _onDocumentSelectedEvent(DocSelectedEvent event)
  {
    openDocument(event.doc.docId, event.doc.pagesCount, 1);
  }

  ///Показывает страницу [page] документа; у того же документа страницы берутся из кэша
  ///[marks] - рамки поверх страниц (номер страницы -> рамки в долях страницы)
  void openDocument(String docId, int pagesCount, int page, {Map<int, List<Rect>> marks = const {}})
  {
    provider.setMarks(marks);
    if (provider.currentImage == null || provider.docId != docId)
    {
      provider.setDocument(docId, page, pagesCount);
      _requestedPage = null;
    }
    requestPage(page);
  }
  void _onDateSelectedEvent(_)
  {
    provider.noDocument();
  }

  void requestPage(int pageNum)
  {
    if(provider.pageExistsInCache(pageNum))
    {
      provider.changePageFromCache(pageNum);
    }
    else
    {
      provider.requestPageState(pageNum);
      _requestedPage = pageNum;
      PageRequest(id: provider.docId, pageNumber: pageNum).sendSignalToRust();
    }
  }

  void nextPage() 
  {
    if (provider.currentPage < provider.maxPage && !provider.isPageLoading) 
    {
      requestPage(provider.currentPage + 1);
    } 
    else 
    {
      _errorService.spawnError('Это последняя страница', severity: ErrorSeverity.info);
    }
  }

  void previousPage() 
  {
    if (provider.currentPage > 1 && !provider.isPageLoading) 
    {
      requestPage(provider.currentPage - 1);
    } 
    else 
    {
      _errorService.spawnError('Это последняя страница', severity: ErrorSeverity.info);
    }
  }
  
  Future<void> dispose() async 
  {
    await _sub.cancel();
    await _documentSelectedEventSub?.cancel();
    await _dateSelectedEventSub?.cancel();
    provider.dispose();
  }
}