//! `calibration.sqlite`: recalibrations made after (or, for a lock mass, during) the acquisition.
//!
//! Bruker software writes each recalibration of a timsTOF run as a calibration state into this
//! database beside `analysis.tdf` or `analysis.tsf`, which keep the calibration of the
//! acquisition. A state has one m/z row per frame (`FrameMzCalibration`, through
//! `FrameMzCalibrationMapping`), the digitizer constants, and for TDF one mobility row per frame
//! (`TimsCalibration`, through `TimsCalibrationMapping`). The rows are already fitted to their
//! frame, so its temperatures are not used.
//!
//! Which state applies was measured with ProteoWizard, which asks Bruker's library for the
//! recalibrated data, on public runs and on edited copies of one: the state with the highest `Id`
//! (not the latest `DateTime`) that has `HasFrameCalibrators` = 1 and covers every frame, for m/z
//! and, in TDF, for mobility. It supplies both. States that do not cover the run are passed over,
//! and without any that does, the calibration of the acquisition applies. The state chosen must
//! be readable: anything else is an error, never a silent return to another calibration.
use crate::tdf::{
    Error, ErrorContext, MetadataDatabase, MetadataLimits, MobilityModel, MzModel, Result,
    TimsCalibration, field, invalid,
    schema::{Columns, tims_calibration},
};
use std::{collections::HashMap, path::Path};

/// The calibration state applied to an acquisition, from its `calibration.sqlite`.
#[derive(Debug)]
pub struct CalibrationState {
    id: i64,
    source: String,
    mz: HashMap<u64, MzModel>,
    mz_of_frame: HashMap<u64, u64>,
    mobility: HashMap<u64, TimsCalibration>,
    mobility_of_frame: HashMap<u64, u64>,
}

const FILE: &str = "calibration.sqlite";

impl CalibrationState {
    /// The state to apply to the acquisition in `directory`, or `None`. `frames` are the
    /// identifiers of all its frames; `mobility` is true for TDF.
    pub(crate) fn open(
        directory: &Path,
        limits: MetadataLimits,
        frames: impl Iterator<Item = u64> + Clone,
        mobility: bool,
    ) -> Result<Option<Self>> {
        Self::open_file(&directory.join(FILE), limits, frames, mobility)
    }

    /// [`Self::open`] for the database at `path`.
    pub(crate) fn open_file(
        path: &Path,
        limits: MetadataLimits,
        frames: impl Iterator<Item = u64> + Clone,
        mobility: bool,
    ) -> Result<Option<Self>> {
        match std::fs::metadata(path) {
            // an empty file is an empty database
            Ok(m) if m.is_file() && m.len() == 0 => return Ok(None),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        }
        Self::read(path, limits, frames, mobility).map_err(|error| {
            error.with_context(ErrorContext {
                path: Some(path.to_owned()),
                ..Default::default()
            })
        })
    }

    fn read(
        path: &Path,
        limits: MetadataLimits,
        frames: impl Iterator<Item = u64> + Clone,
        mobility: bool,
    ) -> Result<Option<Self>> {
        let db = MetadataDatabase::with_limits(path, limits)?;
        let mut states = Vec::new();
        for row in &db.table("CalibrationState")? {
            let c = Columns {
                row,
                table: "CalibrationState",
            };
            if c.i64("HasFrameCalibrators")? == 1 {
                states.push((c.i64("Id")?, c.text("Source")?.unwrap_or_default()));
            }
        }
        states.sort_by_key(|s| std::cmp::Reverse(s.0));
        let mz_mapping = Mapping::load(&db, "FrameMzCalibrationMapping", "FrameMzCalibrationId")?;
        let mobility_mapping = if mobility {
            Some(Mapping::load(
                &db,
                "TimsCalibrationMapping",
                "TimsCalibrationId",
            )?)
        } else {
            None
        };
        for (id, source) in states {
            let mz_of_frame = mz_mapping.of_state(id)?;
            let mobility_of_frame = match &mobility_mapping {
                Some(m) => m.of_state(id)?,
                None => HashMap::new(),
            };
            let covered = frames.clone().all(|f| {
                mz_of_frame.contains_key(&f) && (!mobility || mobility_of_frame.contains_key(&f))
            });
            if covered {
                return Self::load(&db, id, source, mz_of_frame, mobility_of_frame).map(Some);
            }
        }
        Ok(None)
    }

    fn load(
        db: &MetadataDatabase,
        id: i64,
        source: String,
        mz_of_frame: HashMap<u64, u64>,
        mobility_of_frame: HashMap<u64, u64>,
    ) -> Result<Self> {
        let mut digitizer = None;
        of_state(db, "DigitizerConstants", id, |c| {
            digitizer = Some((c.f64("DigitizerTimebase")?, c.f64("DigitizerDelay")?));
            Ok(())
        })?;
        let (timebase, delay) =
            digitizer.ok_or_else(|| missing("DigitizerConstants", "CalibrationState"))?;
        let mut mz = HashMap::new();
        of_state(db, "FrameMzCalibration", id, |c| {
            let model =
                MzModel::of_frame(c.i64("ModelType")?, timebase, delay, |name| c.opt_f64(name))?;
            unique(&mut mz, c.u64("Id")?, model, "FrameMzCalibration", "Id")
        })?;
        if mz_of_frame.values().any(|row| !mz.contains_key(row)) {
            return Err(missing("FrameMzCalibrationMapping", "FrameMzCalibrationId"));
        }
        let mut mobility = HashMap::new();
        if !mobility_of_frame.is_empty() {
            of_state(db, "TimsCalibration", id, |c| {
                let row = tims_calibration(c)?;
                unique(&mut mobility, row.id, row, "TimsCalibration", "Id")
            })?;
        }
        if mobility_of_frame
            .values()
            .any(|row| !mobility.contains_key(row))
        {
            return Err(missing("TimsCalibrationMapping", "TimsCalibrationId"));
        }
        Ok(Self {
            id,
            source,
            mz,
            mz_of_frame,
            mobility,
            mobility_of_frame,
        })
    }

    /// `CalibrationState.Id`.
    pub fn id(&self) -> i64 {
        self.id
    }

    /// The software that wrote the state (`CalibrationState.Source`), for example
    /// `DataAnalysis`, `nupf` (MetaboScape) or `timsTOF` (the online lock mass).
    pub fn source(&self) -> &str {
        &self.source
    }

    pub(crate) fn mz_model(&self, frame: u64) -> Result<MzModel> {
        self.mz_of_frame
            .get(&frame)
            .and_then(|row| self.mz.get(row))
            .copied()
            .ok_or_else(|| self.no_row(frame, "FrameMzCalibrationMapping"))
    }

    pub(crate) fn mobility_model(&self, frame: u64) -> Result<MobilityModel> {
        self.mobility_of_frame
            .get(&frame)
            .and_then(|row| self.mobility.get(row))
            .ok_or_else(|| self.no_row(frame, "TimsCalibrationMapping"))
            .and_then(mobility_model)
    }

    fn no_row(&self, frame: u64, table: &str) -> Error {
        unsupported(
            table,
            "FrameId",
            &format!(
                "calibration state {} has no row for frame {frame} in {FILE}",
                self.id
            ),
        )
    }
}

/// The linear scales come from the acquisition ranges and know nothing of a recalibration, so
/// they are refused when a state applies. `model` is the method to use instead.
pub(crate) fn no_linear_scale(state: Option<&CalibrationState>, model: &str) -> Result<()> {
    match state {
        None => Ok(()),
        Some(state) => Err(Error::Unsupported(format!(
            "a linear scale for a recalibrated acquisition: calibration state {} ({}) of {FILE} \
             applies (see calibration_state); use {model}",
            state.id, state.source
        ))),
    }
}

/// The mobility model of a `TimsCalibration` row.
pub(crate) fn mobility_model(row: &TimsCalibration) -> Result<MobilityModel> {
    if row.model_type != 2 {
        return Err(unsupported(
            "TimsCalibration",
            "ModelType",
            &format!("mobility ModelType {} (only 2 is known)", row.model_type),
        ));
    }
    MobilityModel::new(row.coefficients)
}

fn unsupported(table: &str, column: &str, message: &str) -> Error {
    field(Error::Unsupported(message.into()), table, column)
}

fn missing(table: &str, column: &str) -> Error {
    field(
        invalid("missing rows of the calibration state"),
        table,
        column,
    )
}

fn unique<T>(
    map: &mut HashMap<u64, T>,
    key: u64,
    value: T,
    table: &str,
    column: &str,
) -> Result<()> {
    match map.insert(key, value) {
        None => Ok(()),
        Some(_) => Err(field(invalid("duplicate identifier"), table, column)),
    }
}

/// The rows of one state.
fn of_state(
    db: &MetadataDatabase,
    table: &'static str,
    state: i64,
    mut on_row: impl FnMut(&Columns) -> Result<()>,
) -> Result<()> {
    for row in &db.table(table)? {
        let c = Columns { row, table };
        if c.i64("CalibrationState")? == state {
            on_row(&c)?;
        }
    }
    Ok(())
}

/// A table that names each frame's calibration row, for every state.
struct Mapping {
    table: &'static str,
    /// (state, frame, calibration row)
    rows: Vec<(i64, u64, u64)>,
}

impl Mapping {
    fn load(db: &MetadataDatabase, table: &'static str, column: &str) -> Result<Self> {
        let rows = db
            .table(table)?
            .iter()
            .map(|row| {
                let c = Columns { row, table };
                Ok((
                    c.i64("CalibrationState")?,
                    c.u64("FrameId")?,
                    c.u64(column)?,
                ))
            })
            .collect::<Result<_>>()?;
        Ok(Self { table, rows })
    }

    fn of_state(&self, state: i64) -> Result<HashMap<u64, u64>> {
        let mut map = HashMap::new();
        for &(_, frame, row) in self.rows.iter().filter(|r| r.0 == state) {
            unique(&mut map, frame, row, self.table, "FrameId")?;
        }
        Ok(map)
    }
}
