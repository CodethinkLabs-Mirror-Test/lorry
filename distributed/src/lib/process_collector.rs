use procfs::{
    process::{LimitValue, Process},
    WithCurrentSystemInfo,
};

use prometheus_client::{
    collector::Collector,
    encoding::{DescriptorEncoder, EncodeMetric},
    metrics::gauge::Gauge,
};

#[derive(Debug)]
pub(crate) struct ProcessCollector {}

impl Collector for ProcessCollector {
    fn encode(&self, mut encoder: DescriptorEncoder) -> Result<(), std::fmt::Error> {
        let threads_gauge: Gauge = Gauge::default();
        let vmb_gauge: Gauge = Gauge::default();
        let rmb_gauge: Gauge = Gauge::default();
        let open_fds_gauge: Gauge = Gauge::default();
        let max_fds_gauge: Gauge = Gauge::default();
        let vmm_gauge: Gauge = Gauge::default();

        if let Ok(proc) = Process::myself() {
            if let Ok(stat) = proc.stat() {
                threads_gauge.set(stat.num_threads);
                vmb_gauge.set(stat.vsize.try_into().map_err(|_| std::fmt::Error)?);
                rmb_gauge.set(
                    stat.rss_bytes()
                        .get()
                        .try_into()
                        .map_err(|_| std::fmt::Error)?,
                );
            }

            open_fds_gauge.set(
                proc.fd_count()
                    .unwrap()
                    .try_into()
                    .map_err(|_| std::fmt::Error)?,
            );

            if let Ok(limit) = proc.limits() {
                max_fds_gauge.set(match limit.max_open_files.soft_limit {
                    LimitValue::Value(v) => v.try_into().map_err(|_| std::fmt::Error)?,
                    LimitValue::Unlimited => 0,
                });

                vmm_gauge.set(match limit.max_address_space.soft_limit {
                    LimitValue::Value(v) => v.try_into().map_err(|_| std::fmt::Error)?,
                    LimitValue::Unlimited => 0,
                });
            }
        }

        // https://prometheus.io/docs/instrumenting/writing_clientlibs/#process-metrics
        let threads_encoder = encoder.encode_descriptor(
            "process_threads",
            "Number of OS threads in the process.",
            None,
            threads_gauge.metric_type(),
        )?;
        threads_gauge.encode(threads_encoder)?;

        let vmb_encoder = encoder.encode_descriptor(
            "process_virtual_memory_bytes",
            "Virtual memory size in bytes.",
            None,
            vmb_gauge.metric_type(),
        )?;
        vmb_gauge.encode(vmb_encoder)?;

        let rmb_encoder = encoder.encode_descriptor(
            "process_resident_memory_bytes",
            "Resident memory size in bytes.",
            None,
            rmb_gauge.metric_type(),
        )?;
        rmb_gauge.encode(rmb_encoder)?;

        let open_fds_encoder = encoder.encode_descriptor(
            "process_open_fds",
            "Number of open file descriptors.",
            None,
            open_fds_gauge.metric_type(),
        )?;
        open_fds_gauge.encode(open_fds_encoder)?;

        let max_fds_encoder = encoder.encode_descriptor(
            "process_max_fds",
            "Maximum number of open file descriptors.",
            None,
            max_fds_gauge.metric_type(),
        )?;
        max_fds_gauge.encode(max_fds_encoder)?;

        let vmm_encoder = encoder.encode_descriptor(
            "process_virtual_memory_max_bytes",
            "Maximum amount of virtual memory available in bytes.",
            None,
            vmm_gauge.metric_type(),
        )?;
        vmm_gauge.encode(vmm_encoder)?;
        Ok(())
    }
}
