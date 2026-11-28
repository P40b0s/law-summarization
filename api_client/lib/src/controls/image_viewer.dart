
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


class _ImageViewerState extends State<ImageViewer> 
{
  ImageViewerService get _service => widget.service ?? context.appServices.imageViewerService;
  @override
  void initState() 
  {
    super.initState();
  }

  // @override
  // Future<void> dispose() async
  // {
  //   await _rustSubscription.cancel();
  //   super.dispose();
  // }

  Widget _image()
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
          onPointerSignal: (pointerSignal) 
          {
            if (pointerSignal is PointerScrollEvent) 
            {
              if (pointerSignal.scrollDelta.dy < 0) 
              {
                _service.previousPage();
              } 
              else if (pointerSignal.scrollDelta.dy > 0) 
              {
                _service.nextPage();
              }
            }
          },
          child: Image.memory(
                key: _service.provider.imageKey,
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
                  child: _image(),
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