import 'package:api_client/src/bindings/signals/signals.dart';

/// Ключи сортировки из первой строки `complexName`: `<вид> <орган> от ДД.ММ.ГГГГ № <номер>`
/// (тот же формат разбирает сервер в `summarization-core/src/requisites.rs`).
/// Принявшего органа и даты документа в карточке списка нет, поэтому они берутся из реквизитов
typedef DocumentRequisites = ({String authority, DateTime? date});

final _date = RegExp(r'^(\d{2})\.(\d{2})\.(\d{4})');

DocumentRequisites requisitesOf(String complexName)
{
  final line = complexName.split('\n').first.trim();
  final at = line.lastIndexOf(' от ');
  if (at < 0)
  {
    return (authority: authorityOf(line), date: null);
  }
  final match = _date.firstMatch(line.substring(at + 4).trim());
  final date = match == null ? null : DateTime(int.parse(match[3]!), int.parse(match[2]!), int.parse(match[1]!));
  return (authority: authorityOf(line.substring(0, at).trim()), date: date);
}

/// Орган - часть реквизитов после вида документа: со второго слова с заглавной буквы
/// («Указ Президента Российской Федерации» -> «Президента Российской Федерации»), поэтому указы и распоряжения
/// одного органа идут вместе. Если такого слова нет («Федеральный закон») - весь вид
String authorityOf(String kind)
{
  final words = kind.split(' ').where((w) => w.isNotEmpty).toList();
  for (var i = 1; i < words.length; i++)
  {
    final first = words[i][0];
    if (first != first.toLowerCase())
    {
      return words.skip(i).join(' ');
    }
  }
  return kind;
}

/// Список в порядке [sort]. `none` - порядок сервера. Документы без даты в реквизитах - в конце при любом направлении,
/// при равных ключах - по второму ключу (орган / дата), затем по номеру ЕО, чтобы порядок не прыгал при обновлении
List<Document> sortDocuments(List<Document> documents, DocumentsSort sort, bool descending)
{
  if (sort == DocumentsSort.none)
  {
    return documents;
  }
  // ключи считаются один раз на документ, а не в каждом сравнении
  final keyed = [for (final doc in documents) (doc: doc, key: _key(requisitesOf(doc.complexName)))];
  final direction = descending ? -1 : 1;
  int byAuthority(_Key a, _Key b) => a.authority.compareTo(b.authority);
  int byDate(_Key a, _Key b)
  {
    if (a.date == null || b.date == null)
    {
      return a.date == null ? (b.date == null ? 0 : 1) : -1;
    }
    return a.date!.compareTo(b.date!);
  }
  keyed.sort((a, b)
  {
    final (primary, secondary) = sort == DocumentsSort.authority ? (byAuthority, byDate) : (byDate, byAuthority);
    final missing = sort == DocumentsSort.date && (a.key.date == null) != (b.key.date == null);
    var result = missing ? byDate(a.key, b.key) : direction * primary(a.key, b.key);
    if (result == 0) result = secondary(a.key, b.key);
    if (result == 0) result = a.doc.eoNumber.compareTo(b.doc.eoNumber);
    return result;
  });
  return [for (final item in keyed) item.doc];
}

typedef _Key = ({String authority, DateTime? date});

/// без учета регистра и «ё», иначе «ФНС» встал бы перед «Федерального» по кодам символов
_Key _key(DocumentRequisites requisites) =>
  (authority: requisites.authority.toLowerCase().replaceAll('ё', 'е'), date: requisites.date);
