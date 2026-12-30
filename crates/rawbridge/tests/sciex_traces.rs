//! The library gives the pump and pressure traces of a SCIEX run in the unit the file states.
//! msconvert calls every pressure pascal and every flow microliters per minute, whatever the file
//! says, and `rawbridge convert` writes that. The files are public and not in the repository (see
//! docs/differences/reader-sciex.md); a test without its file is skipped.

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use rawbridge::{Chromatogram, ChromatogramKind, ChromatogramUnit};
use std::path::PathBuf;

/// The pressure and flow traces of the first sample of `wiff`.
fn traces(wiff: &str) -> Option<Vec<Chromatogram>> {
    let path = PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
        .join("Data/public/rawbridge/sciex")
        .join(wiff);
    if !path.is_file() {
        require_fixtures::skip(format!("missing {}", path.display()));
        return None;
    }
    let run = rawbridge::open(&path).unwrap_or_else(|e| panic!("{wiff}: {e}"));
    let list = run.chromatograms().unwrap();
    let all = list.iter().map(Result::unwrap);
    Some(
        all.filter(|c| {
            matches!(
                c.kind,
                ChromatogramKind::Pressure | ChromatogramKind::FlowRate
            )
        })
        .collect(),
    )
}

#[test]
fn pressure_and_flow_have_the_unit_of_the_file() {
    let nanoliters = || ChromatogramUnit::Other("nanoliters per minute".into());
    // the device's channels: Column Pressure (psi), Pump A and Pump B Flowrate (nL/min)
    if let Some(traces) = traces("PXD009850/B5801_rep2.wiff") {
        let units: Vec<_> = traces.iter().map(|c| c.unit.clone().unwrap()).collect();
        let device = [ChromatogramUnit::Psi, nanoliters(), nanoliters()];
        assert_eq!(units, [device.clone(), device].concat());
    }
    // two such devices with their pressures in bar
    if let Some(traces) = traces("edited/14_unitBar.wiff") {
        assert_eq!(traces[0].unit, Some(ChromatogramUnit::Bar));
        assert_eq!(traces[1].unit, Some(nanoliters()));
        assert_eq!(traces[3].unit, Some(ChromatogramUnit::Bar));
    }
    // two pressures in bar; msconvert leaves out the channels not named pressure or flow
    if let Some(traces) = traces("PXD002537/20150520_MRM_HIS_AS_13_S6_240min_prop_try.wiff") {
        let units: Vec<_> = traces.iter().map(|c| c.unit.clone()).collect();
        assert_eq!(units, vec![Some(ChromatogramUnit::Bar); 2]);
    }
}
