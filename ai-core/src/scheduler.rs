//! Приоритетный доступ к llama.
//!
//! Слоты llama ограничены семафором (`ai.parallel`). Запросы с приоритетом `High` (суммаризация)
//! занимают слот сразу. `Low` (проверки и прочие фоновые задачи) не начинаются, пока открыта хотя бы одна
//! high-сессия или ждет слот high-запрос: если low уже получил слот, а за это время появился high - слот
//! возвращается и low ждет окончания сессии.
//! Уже отправленный в llama запрос не прерывается, high в худшем случае ждет один low-запрос.

use std::{pin::pin, sync::{Arc, atomic::{AtomicUsize, Ordering}}};

use tokio::sync::{Notify, Semaphore, SemaphorePermit};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Priority
{
    /// суммаризация - всегда в первую очередь
    High,
    /// фоновые задачи, ставятся на паузу пока работает high
    Low,
}

pub(crate) struct PriorityGate
{
    slots: Semaphore,
    /// открытые high-сессии + high-запросы, ожидающие или занимающие слот
    high: AtomicUsize,
    /// будит low-запросы, когда high-сессий не осталось
    resumed: Notify,
}

impl PriorityGate
{
    pub fn new(parallel: usize) -> Self
    {
        Self
        {
            slots: Semaphore::new(parallel),
            high: AtomicUsize::new(0),
            resumed: Notify::new(),
        }
    }

    pub async fn acquire(self: &Arc<Self>, priority: Priority) -> SlotPermit<'_>
    {
        match priority
        {
            Priority::High =>
            {
                // пока high ждет слот, low не забирают освобождающиеся слоты
                let session = self.open_session();
                let permit = self.slots.acquire().await.expect("семафор llama не закрывается");
                SlotPermit { _permit: permit, _session: Some(session) }
            }
            Priority::Low => loop
            {
                // подписка до проверки счетчика, иначе можно пропустить пробуждение между проверкой и ожиданием
                let mut resumed = pin!(self.resumed.notified());
                resumed.as_mut().enable();
                if self.high.load(Ordering::Acquire) == 0
                {
                    let permit = self.slots.acquire().await.expect("семафор llama не закрывается");
                    if self.high.load(Ordering::Acquire) == 0
                    {
                        return SlotPermit { _permit: permit, _session: None };
                    }
                    // пока ждали слот появился high - отдаем слот ему
                    drop(permit);
                }
                resumed.await;
            }
        }
    }

    pub fn open_session(self: &Arc<Self>) -> HighPrioritySession
    {
        self.high.fetch_add(1, Ordering::AcqRel);
        HighPrioritySession { gate: Arc::clone(self) }
    }

    /// сколько high-сессий и запросов сейчас активно
    #[cfg(test)]
    pub fn high_active(&self) -> usize
    {
        self.high.load(Ordering::Acquire)
    }
}

/// Слот llama на время одного запроса
pub(crate) struct SlotPermit<'a>
{
    _permit: SemaphorePermit<'a>,
    _session: Option<HighPrioritySession>,
}

/// Пока сессия жива, low-запросы не начинаются. Открывается на всю пачку работы с высоким приоритетом,
/// чтобы low не вклинивались в паузы между запросами (скачивание страниц, запись в БД)
pub struct HighPrioritySession
{
    gate: Arc<PriorityGate>,
}

impl Drop for HighPrioritySession
{
    fn drop(&mut self)
    {
        if self.gate.high.fetch_sub(1, Ordering::AcqRel) == 1
        {
            self.gate.resumed.notify_waiters();
        }
    }
}

#[cfg(test)]
mod tests
{
    use super::*;
    use std::time::Duration;
    use tokio::time::timeout;

    const WAIT: Duration = Duration::from_millis(50);

    #[tokio::test]
    async fn low_waits_for_session()
    {
        let gate = Arc::new(PriorityGate::new(1));
        let session = gate.open_session();
        assert!(timeout(WAIT, gate.acquire(Priority::Low)).await.is_err(), "low не должен начинаться во время сессии");
        // high во время сессии проходит
        drop(timeout(WAIT, gate.acquire(Priority::High)).await.expect("high должен получить слот"));
        let waiter = tokio::spawn({
            let gate = Arc::clone(&gate);
            async move { drop(gate.acquire(Priority::Low).await) }
        });
        tokio::time::sleep(WAIT).await;
        assert!(!waiter.is_finished());
        drop(session);
        timeout(WAIT, waiter).await.expect("low должен продолжиться после закрытия сессии").unwrap();
    }

    #[tokio::test]
    async fn low_queued_for_slot_yields_to_high()
    {
        let gate = Arc::new(PriorityGate::new(1));
        let busy = gate.acquire(Priority::High).await;
        // low встает в очередь семафора раньше high
        let low = tokio::spawn({
            let gate = Arc::clone(&gate);
            async move { let _p = gate.acquire(Priority::Low).await; gate.high_active() }
        });
        tokio::time::sleep(WAIT).await;
        let high = tokio::spawn({
            let gate = Arc::clone(&gate);
            async move { let _p = gate.acquire(Priority::High).await; tokio::time::sleep(WAIT).await; }
        });
        tokio::time::sleep(WAIT).await;
        drop(busy);
        // слот достается high, low получает его только когда high закончил
        assert_eq!(timeout(WAIT * 4, low).await.unwrap().unwrap(), 0);
        assert!(high.is_finished());
    }

    #[tokio::test]
    async fn low_runs_in_parallel_without_high()
    {
        let gate = Arc::new(PriorityGate::new(2));
        let _a = timeout(WAIT, gate.acquire(Priority::Low)).await.unwrap();
        let _b = timeout(WAIT, gate.acquire(Priority::Low)).await.unwrap();
        assert!(timeout(WAIT, gate.acquire(Priority::Low)).await.is_err(), "слотов только 2");
    }
}
