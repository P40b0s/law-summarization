//! Запросы к порталу publication.pravo.gov.ru: поиск документов выбранных подписантов и страницы в PNG.
//! Общий для всех подсервисов, создается один раз и передается в них через `Arc`.

mod configuration;
mod service;

pub use configuration::{PublicationConfiguration, SignatoryFilter, test_configuration};
pub use publication_client::{DocumentType, PublicationApiClient, PublicationDocumentCard, ReqwestPublicationApiClient, SignatoryAuthority};
pub use service::PublicationService;

/// Сервис портала на reqwest-клиенте, его используют все подсервисы
pub type PortalService = PublicationService<ReqwestPublicationApiClient>;
