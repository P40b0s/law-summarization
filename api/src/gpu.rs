//! Метрики видеокарт машины с моделью: опрос экспортера `nvidia_gpu_exporter` (формат Prometheus).
//! Адаптер к внешней системе, клиенту метрики уходят событием SSE `GpuStats`

use std::time::Duration;

use anyhow::Context;
use shared::{GpuInfo, SseMessage};
use tokio::sync::watch;
use tracing::{info, warn};

const POLL: Duration = Duration::from_secs(10);

/// Опрашивает экспортер, последнее значение - в `watch` (новый подписчик получает его сразу).
/// Без адреса не запускается, значение остается `None`
pub fn start(metrics_url: Option<String>) -> watch::Receiver<Option<SseMessage>>
{
    let (sender, receiver) = watch::channel(None);
    let Some(url) = metrics_url else { return receiver };
    info!("Метрики GPU: {}", url);
    tokio::spawn(async move
    {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .expect("http клиент метрик GPU");
        let mut interval = tokio::time::interval(POLL);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut failing = false;
        loop
        {
            interval.tick().await;
            let message = match read(&client, &url).await
            {
                Ok(gpus) =>
                {
                    if failing { info!("Метрики GPU снова доступны"); }
                    failing = false;
                    SseMessage::GpuStats { gpus, error: None }
                }
                Err(e) =>
                {
                    // в лог только смена состояния, не каждые 10 сек
                    if !failing { warn!("Метрики GPU недоступны: {:#}", e); }
                    failing = true;
                    SseMessage::GpuStats { gpus: Vec::new(), error: Some(format!("{:#}", e)) }
                }
            };
            // подписчиков может не быть - значение все равно хранится
            sender.send_replace(Some(message));
        }
    });
    receiver
}

async fn read(client: &reqwest::Client, url: &str) -> anyhow::Result<Vec<GpuInfo>>
{
    let text = client.get(url).send().await?.error_for_status()?.text().await.context("Ответ экспортера")?;
    let gpus = parse(&text);
    anyhow::ensure!(!gpus.is_empty(), "в ответе экспортера нет метрик nvidia_smi_*");
    Ok(gpus)
}

/// Метрики `nvidia_smi_*` по видеокартам (метка `uuid`), в порядке появления
fn parse(text: &str) -> Vec<GpuInfo>
{
    let mut gpus: Vec<(&str, GpuInfo)> = Vec::new();
    for line in text.lines()
    {
        let Some(metric) = line.strip_prefix("nvidia_smi_") else { continue };
        let Some((name, labels, value)) = split(metric) else { continue };
        let Some(uuid) = label(labels, "uuid") else { continue };
        let index = match gpus.iter().position(|(u, _)| *u == uuid)
        {
            Some(i) => i,
            None =>
            {
                gpus.push((uuid, GpuInfo::default()));
                gpus.len() - 1
            }
        };
        let gpu = &mut gpus[index].1;
        const MB: f64 = 1024.0 * 1024.0;
        match name
        {
            "gpu_info" => gpu.name = label(labels, "name").unwrap_or_default().to_owned(),
            "temperature_gpu" => gpu.temperature_c = value as f32,
            "utilization_gpu_ratio" => gpu.utilization_percent = (value * 100.0) as f32,
            "memory_used_bytes" => gpu.memory_used_mb = (value / MB) as u32,
            "memory_total_bytes" => gpu.memory_total_mb = (value / MB) as u32,
            "power_draw_watts" => gpu.power_w = value as f32,
            "enforced_power_limit_watts" => gpu.power_limit_w = Some(value as f32),
            "fan_speed_ratio" => gpu.fan_percent = Some((value * 100.0) as f32),
            _ => (),
        }
    }
    gpus.into_iter().map(|(_, gpu)| gpu).collect()
}

/// `name{labels} value [timestamp]` -> (name, labels, value)
fn split(line: &str) -> Option<(&str, &str, f64)>
{
    let (name, rest) = match line.find('{')
    {
        Some(open) =>
        {
            let close = line.rfind('}')?;
            (&line[..open], (&line[open + 1..close], &line[close + 1..]))
        }
        None =>
        {
            let (name, value) = line.split_once(' ')?;
            (name, ("", value))
        }
    };
    let (labels, value) = rest;
    let value = value.split_whitespace().next()?.parse().ok()?;
    Some((name, labels, value))
}

/// Значение метки без экранирования (`uuid` и `name` его не содержат)
fn label<'a>(labels: &'a str, key: &str) -> Option<&'a str>
{
    let mut rest = labels;
    while let Some(eq) = rest.find("=\"")
    {
        let name = rest[..eq].trim_start_matches([',', ' ']);
        let value_start = eq + 2;
        let value_end = value_start + rest[value_start..].find('"')?;
        if name == key
        {
            return Some(&rest[value_start..value_end]);
        }
        rest = &rest[value_end + 1..];
    }
    None
}

#[cfg(test)]
mod tests
{
    use super::*;

    #[test]
    fn parses_nvidia_gpu_exporter()
    {
        let text = r#"
# HELP nvidia_smi_temperature_gpu temperature.gpu
# TYPE nvidia_smi_temperature_gpu gauge
nvidia_smi_temperature_gpu{uuid="GPU-a"} 71
nvidia_smi_gpu_info{driver_model_current="",name="NVIDIA GeForce RTX 3090",uuid="GPU-a",vbios_version="94.02"} 1
nvidia_smi_utilization_gpu_ratio{uuid="GPU-a"} 0.97
nvidia_smi_memory_used_bytes{uuid="GPU-a"} 2.2548578304e+10
nvidia_smi_memory_total_bytes{uuid="GPU-a"} 2.5769803776e+10
nvidia_smi_power_draw_watts{uuid="GPU-a"} 298.51
nvidia_smi_enforced_power_limit_watts{uuid="GPU-a"} 300
nvidia_smi_fan_speed_ratio{uuid="GPU-a"} 0.8
nvidia_smi_temperature_gpu{uuid="GPU-b"} 40
nvidia_smi_command_exit_code 0
go_goroutines 9
"#;
        let gpus = parse(text);
        assert_eq!(gpus.len(), 2);
        assert_eq!(gpus[0], GpuInfo
        {
            name: "NVIDIA GeForce RTX 3090".to_owned(),
            temperature_c: 71.0,
            utilization_percent: 97.0,
            memory_used_mb: 21504,
            memory_total_mb: 24576,
            power_w: 298.51,
            power_limit_w: Some(300.0),
            fan_percent: Some(80.0),
        });
        assert_eq!((gpus[1].temperature_c, gpus[1].name.as_str()), (40.0, ""));
        assert!(parse("go_goroutines 9\n").is_empty());
    }
}
