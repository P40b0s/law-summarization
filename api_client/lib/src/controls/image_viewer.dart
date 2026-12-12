
import 'dart:typed_data';

import 'package:api_client/src/services.dart';
import 'package:api_client/src/services/image_viewer_service.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';

class ImageViewer extends StatefulWidget 
{
  ///просмотрщик страниц, по умолчанию - вкладки суммаризации
  final ImageViewerService? service;
  const ImageViewer({super.key, this.service});
  @override
  State<ImageViewer> createState() => _ImageViewerState();
}


///Лупа: пока зажата правая кнопка мыши, под курсором полоса во всю ширину с увеличенным сканом,
///колесо при зажатой кнопке меняет увеличение, отпустил - полоса пропала
const _lensZoomMin = 1.5;
const _lensZoomMax = 4.0;
const _lensZoomStep = 0.25;
///высота полосы от высоты области просмотра: при x2 это 4-5 строк текста обычного документа
const _lensHeight = 0.2;

class _ImageViewerState extends State<ImageViewer>
{
  ImageViewerService get _service => widget.service ?? context.appServices.imageViewerService;
  ///где курсор, пока зажата правая кнопка (координаты области просмотра); `null` - лупы нет
  Offset? _lens;
  ///увеличение лупы, между нажатиями сохраняется
  double _lensZoom = 2;

  void _onPointerDown(PointerDownEvent event)
  {
    if (event.kind == PointerDeviceKind.mouse && event.buttons & kSecondaryMouseButton != 0)
    {
      setState(() => _lens = event.localPosition);
    }
  }

  void _onPointerMove(PointerMoveEvent event)
  {
    if (_lens != null) setState(() => _lens = event.localPosition);
  }

  void _hideLens(PointerEvent _)
  {
    if (_lens != null) setState(() => _lens = null);
  }

  ///колесо: с лупой - ее увеличение, без лупы - листание страниц
  void _onPointerSignal(PointerSignalEvent event)
  {
    if (event is! PointerScrollEvent || event.scrollDelta.dy == 0) return;
    final up = event.scrollDelta.dy < 0;
    if (_lens != null)
    {
      setState(() => _lensZoom = (_lensZoom + (up ? _lensZoomStep : -_lensZoomStep)).clamp(_lensZoomMin, _lensZoomMax));
    }
    else if (up)
    {
      _service.previousPage();
    }
    else
    {
      _service.nextPage();
    }
  }

  ///Страница с рамками отличий поверх (они же видны и в лупе - она показывает этот же виджет)
  Widget _page(Key? key)
  {
    final provider = _service.provider;
    final marks = provider.currentMarks;
    final image = _image(key);
    final size = marks.isEmpty ? null : pngSize(provider.currentImage!);
    if (size == null) return image;
    return Stack(
      fit: StackFit.expand,
      children: [
        image,
        IgnorePointer(child: CustomPaint(painter: _MarksPainter(marks, size))),
      ],
    );
  }

  Widget _image(Key? key)
  {
    return Image.memory(
      key: key,
      _service.provider.currentImage!,
      fit: BoxFit.contain,
      errorBuilder: (context, error, stackTrace) 
      {
        return Center(
          child: Column(
            mainAxisAlignment: MainAxisAlignment.center,
            children: [
              const Icon(Icons.error, size: 50, color: Colors.red),
              const SizedBox(height: 10),
              const Text('Не удалось загрузить изображение'),
            ],
          ),
        );
      },
    );
  }

  ///Полоса лупы: то же изображение, увеличенное вокруг курсора, обрезанное по полосе
  Widget _lensStrip(Size viewport, Offset at)
  {
    final height = (viewport.height * _lensHeight).clamp(80.0, viewport.height);
    final top = (at.dy - height / 2).clamp(0.0, viewport.height - height);
    final scheme = Theme.of(context).colorScheme;
    return Positioned(
      left: 0,
      right: 0,
      top: top,
      height: height,
      child: IgnorePointer(
        //тень - под полосой (поверх она затемняет скан), рамка - поверх
        child: DecoratedBox(
          decoration: const BoxDecoration(color: Colors.white, boxShadow: [BoxShadow(color: Colors.black26, blurRadius: 8)]),
          child: DecoratedBox(
            position: DecorationPosition.foreground,
            decoration: BoxDecoration(border: Border.all(color: scheme.primary, width: 2)),
            child: ClipRect(
              child: OverflowBox(
                alignment: Alignment.topLeft,
                minWidth: viewport.width,
                maxWidth: viewport.width,
                minHeight: viewport.height,
                maxHeight: viewport.height,
                child: Transform.translate(
                  offset: Offset(0, -top),
                  //точка под курсором остается на месте, вокруг нее - увеличение
                  child: Transform(
                    transform: Matrix4.identity()
                      ..translateByDouble(at.dx, at.dy, 0, 1)
                      ..scaleByDouble(_lensZoom, _lensZoom, 1, 1)
                      ..translateByDouble(-at.dx, -at.dy, 0, 1),
                    //те же байты: декодированное изображение берется из кэша, повторного декодирования нет
                    child: _page(null),
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _imageArea()
  {
    if (_service.provider.isPageLoading || _service.provider.currentImage == null) 
    {
      return const Center(child: CircularProgressIndicator());
    }
    // Показываем изображение с анимацией
    //FIXME анимация не работает, иправить потом или вообще убрать ее
    return AnimatedSwitcher(
      duration: const Duration(milliseconds: 800), // Увеличили длительность
      transitionBuilder: (Widget child, Animation<double> animation) 
      {
        // Комбинированная анимация - более заметная
        return FadeTransition(
          opacity: animation,
          child: ScaleTransition(
            scale: Tween<double>(begin: 0.8, end: 1.0).animate(
              CurvedAnimation(parent: animation, curve: Curves.easeOutBack),
            ),
            child: child,
          ),
        );
      },
      child: Listener(
        onPointerSignal: _onPointerSignal,
        onPointerDown: _onPointerDown,
        onPointerMove: _onPointerMove,
        onPointerUp: _hideLens,
        onPointerCancel: _hideLens,
        child: LayoutBuilder(
          builder: (context, constraints)
          {
            final lens = _lens;
            return Stack(
              children: [
                Positioned.fill(child: _page(_service.provider.imageKey)),
                if (lens != null) _lensStrip(constraints.biggest, lens),
              ],
            );
          },
        ),
      ),
    );
  }


  // void _showSnackBar(String message) {
  //   ScaffoldMessenger.of(context).showSnackBar(
  //     SnackBar(
  //       content: Text(message),
  //       duration: Duration(seconds: 1),
  //     ),
  //   );
  // }

  void _goToPage() 
  {
    showDialog(
      context: context,
      builder: (context) => AlertDialog(
        title: Text('Перейти на страницу'),
        content: TextField(
          keyboardType: TextInputType.number,
          decoration: InputDecoration(
            labelText: 'Номер страницы (1-${_service.provider.maxPage})',
            border: OutlineInputBorder(),
          ),
          
          onSubmitted: (value) 
          {
            final int? page = int.tryParse(value);
            if (page != null && page >= 1 && page <= _service.provider.maxPage) 
            {
              _service.requestPage(page);
              Navigator.pop(context);
            } 
            else 
            {
              ScaffoldMessenger.of(context).showSnackBar(
                SnackBar(content: Text('Введите число от 1 до ${_service.provider.maxPage}')),
              );
            }
          },
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context),
            child: Text('Отмена'),
          ),
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) 
  {
    return ListenableBuilder(
      listenable: _service.provider,
      builder: (_, _)
      {
        if (_service.provider.currentImage != null)
        {
          return Column(
            textDirection: TextDirection.ltr,
            children: [
              // Область с изображением
              Expanded(
                flex: 10,
                child: Container(
                  padding: EdgeInsets.all(1),
                  child: _imageArea(),
                ),
              ),
              
              // Панель управления
              Expanded(
                flex: 1,
                  child: Wrap(
                
                    children: [
                      // Кнопка "Предыдущая"
                      Padding(
                      padding: EdgeInsets.all(5.0),
                      child: ElevatedButton.icon(
                        icon: const Icon(Icons.navigate_before),
                        onPressed: _service.previousPage,
                        label: const Text('Предыдущая'),
                        style: ElevatedButton.styleFrom(
                          textStyle: TextStyle(fontFamily: 'Roboto'),
                          shape: RoundedRectangleBorder(
                            borderRadius: BorderRadius.all(Radius.circular(8)),
                          ),
                        ),
                      ),
                      ),
                      
                      // Индикатор страницы с возможностью ввода
                      Padding(
                      padding: EdgeInsets.all(5.0),
                      child:  InkWell(
                        onTap: _goToPage,
                        child: Container(
                          height: 33,
                          padding: EdgeInsets.all(2),
                          decoration: BoxDecoration(
                            border: Border.all(color: Colors.grey),
                            borderRadius: BorderRadius.circular(4),
                          ),
                          child: Text(
                            'Страница ${_service.provider.currentPage} из ${_service.provider.maxPage}',
                            style: TextStyle(fontSize: 16),
                          ),
                        ),
                      ),
                      ),
                      
                      const Padding(
                        padding: EdgeInsets.all(5.0),
                        child: Tooltip(
                          message: 'Лупа: зажмите правую кнопку мыши на странице и ведите по строкам, колесо - увеличение (1,5-4 раза)',
                          child: Icon(Icons.search, size: 28),
                        ),
                      ),

                      // Кнопка "Следующая"
                      Padding(
                      padding: EdgeInsets.all(5.0),
                      child: ElevatedButton.icon(
                        icon: const Icon(Icons.navigate_next),
                        onPressed: _service.nextPage,
                        label: const Text('Следующая'),
                        style: ElevatedButton.styleFrom(
                          textStyle: TextStyle(fontFamily: 'Roboto'),
                          shape: RoundedRectangleBorder(
                            borderRadius: BorderRadius.all(Radius.circular(8)),
                          ),
                        ),
                      ),
                      ),
                    ],
                  ),
                ),
            ],
          );
          }
          else
          {
            return SizedBox.shrink();
          }
        }
      );
  }
}
///Размер изображения PNG из заголовка IHDR (без декодирования), не PNG - `null`
Size? pngSize(Uint8List png)
{
  const signature = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
  if (png.length < 24) return null;
  for (var i = 0; i < signature.length; i++)
  {
    if (png[i] != signature[i]) return null;
  }
  final header = ByteData.sublistView(png, 16, 24);
  final width = header.getUint32(0);
  final height = header.getUint32(4);
  return width == 0 || height == 0 ? null : Size(width.toDouble(), height.toDouble());
}

///Рамки отличий поверх страницы: доли страницы -> место изображения, вписанного в область (`BoxFit.contain`)
class _MarksPainter extends CustomPainter
{
  final List<Rect> marks;
  final Size imageSize;
  _MarksPainter(this.marks, this.imageSize);

  @override
  void paint(Canvas canvas, Size size)
  {
    final fitted = applyBoxFit(BoxFit.contain, imageSize, size).destination;
    final page = Alignment.center.inscribe(fitted, Offset.zero & size);
    //полупрозрачные заливка и контур: штрихи букв под рамкой видны
    final fill = Paint()..color = Colors.red.withValues(alpha: 0.08);
    final stroke = Paint()
      ..color = Colors.red.shade700.withValues(alpha: 0.5)
      ..style = PaintingStyle.stroke
      ..strokeWidth = 1;
    for (final m in marks)
    {
      //чуть шире символов: рамка не закрывает буквы
      final rect = Rect.fromLTRB(
        page.left + m.left * page.width,
        page.top + m.top * page.height,
        page.left + m.right * page.width,
        page.top + m.bottom * page.height,
      ).inflate(3);
      canvas.drawRect(rect, fill);
      canvas.drawRect(rect, stroke);
    }
  }

  @override
  bool shouldRepaint(_MarksPainter old) => !identical(old.marks, marks) || old.imageSize != imageSize;
}
