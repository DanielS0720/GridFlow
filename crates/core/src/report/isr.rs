use serde::{Deserialize, Serialize};

use super::DateRange;
use crate::{CoreError, Currency};

/// The highest rate a rate-based regime accepts: 10 000 basis points is 100 %.
const MAX_RATE_BP: u32 = 10_000;

/// The rate `persona_moral_general` uses when none is given: 30 % (LISR art. 9).
const PERSONA_MORAL_RATE_BP: u32 = 3000;

/// The tax regime of the business, which decides how the ISR (income tax) estimate is made.
///
/// `None` is for a business that is not registered with the SAT: there is no estimate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaxRegime {
    None,
    ResicoPf,
    ActividadEmpresarial,
    PersonaMoralGeneral,
    Custom,
}

impl TaxRegime {
    /// Every regime, in declaration order.
    pub const ALL: &'static [TaxRegime] = &[
        TaxRegime::None,
        TaxRegime::ResicoPf,
        TaxRegime::ActividadEmpresarial,
        TaxRegime::PersonaMoralGeneral,
        TaxRegime::Custom,
    ];

    /// The stable snake_case string stored in the database. Never change an existing value.
    pub fn key(&self) -> &'static str {
        match self {
            TaxRegime::None => "none",
            TaxRegime::ResicoPf => "resico_pf",
            TaxRegime::ActividadEmpresarial => "actividad_empresarial",
            TaxRegime::PersonaMoralGeneral => "persona_moral_general",
            TaxRegime::Custom => "custom",
        }
    }

    /// The inverse of [`TaxRegime::key`].
    pub fn from_key(key: &str) -> Option<TaxRegime> {
        TaxRegime::ALL.iter().copied().find(|r| r.key() == key)
    }
}

/// The amount a rate-based ISR estimate is computed on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IsrBasis {
    Income,
    OperatingProfit,
}

impl IsrBasis {
    /// Every basis, in declaration order.
    pub const ALL: &'static [IsrBasis] = &[IsrBasis::Income, IsrBasis::OperatingProfit];

    /// The stable snake_case string stored in the database. Never change an existing value.
    pub fn key(&self) -> &'static str {
        match self {
            IsrBasis::Income => "income",
            IsrBasis::OperatingProfit => "operating_profit",
        }
    }

    /// The inverse of [`IsrBasis::key`].
    pub fn from_key(key: &str) -> Option<IsrBasis> {
        IsrBasis::ALL.iter().copied().find(|b| b.key() == key)
    }
}

/// The tax regime setting of a business: the regime plus, for the rate-based ones, the rate
/// (in basis points, 3000 = 30 %) and the amount it applies to.
///
/// Build it from user input and pass it through [`IsrConfig::validate`]; [`estimate_isr`] expects
/// the normalised result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct IsrConfig {
    pub regime: TaxRegime,
    pub rate_bp: Option<u32>,
    pub basis: Option<IsrBasis>,
}

fn invalid(reason: &'static str) -> CoreError {
    CoreError::InvalidTaxRegime(reason)
}

fn must_be_absent<T>(value: Option<T>, reason: &'static str) -> Result<(), CoreError> {
    match value {
        Some(_) => Err(invalid(reason)),
        None => Ok(()),
    }
}

/// The regimes whose basis is always the operating profit accept it as input, so that a
/// normalised config can be validated again, but not the income.
fn must_be_operating_profit(
    basis: Option<IsrBasis>,
    reason: &'static str,
) -> Result<(), CoreError> {
    match basis {
        None | Some(IsrBasis::OperatingProfit) => Ok(()),
        Some(IsrBasis::Income) => Err(invalid(reason)),
    }
}

fn check_rate(rate_bp: u32) -> Result<u32, CoreError> {
    if (1..=MAX_RATE_BP).contains(&rate_bp) {
        Ok(rate_bp)
    } else {
        Err(invalid("the rate must be between 1 and 10000 basis points"))
    }
}

impl IsrConfig {
    /// Checks the setting against the rules of its regime and returns it normalised, or
    /// [`CoreError::InvalidTaxRegime`] with the rule it breaks.
    ///
    /// - `none`: no rate and no basis.
    /// - `resico_pf`: `base` must be MXN, because the RESICO table is in pesos; no rate and no
    ///   basis, since the rate comes from the table.
    /// - `actividad_empresarial`: a rate in 1..=10 000 is required; the basis is absent or
    ///   `OperatingProfit`, never `Income`. The result has the basis `OperatingProfit`.
    /// - `persona_moral_general`: the rate is optional and defaults to 3000 (30 %); the basis is
    ///   absent or `OperatingProfit`, never `Income`. The result has the rate and the basis
    ///   `OperatingProfit`.
    /// - `custom`: a rate in 1..=10 000 and a basis are both required.
    ///
    /// So a normalised rate-based config always has a rate and a basis, which is what
    /// [`estimate_isr`] relies on, and validating a normalised config returns it unchanged. That
    /// lets a client send back the settings it read.
    pub fn validate(&self, base: Currency) -> Result<IsrConfig, CoreError> {
        match self.regime {
            TaxRegime::None => {
                must_be_absent(self.rate_bp, "none takes no rate")?;
                must_be_absent(self.basis, "none takes no basis")?;
                Ok(*self)
            }
            TaxRegime::ResicoPf => {
                if base.code() != "MXN" {
                    return Err(invalid("resico_pf requires MXN as the base currency"));
                }
                must_be_absent(self.rate_bp, "resico_pf takes no rate")?;
                must_be_absent(self.basis, "resico_pf takes no basis")?;
                Ok(*self)
            }
            TaxRegime::ActividadEmpresarial => {
                must_be_operating_profit(
                    self.basis,
                    "actividad_empresarial can only use operating_profit",
                )?;
                let rate_bp = self
                    .rate_bp
                    .ok_or_else(|| invalid("actividad_empresarial requires a rate"))?;
                Ok(IsrConfig {
                    regime: self.regime,
                    rate_bp: Some(check_rate(rate_bp)?),
                    basis: Some(IsrBasis::OperatingProfit),
                })
            }
            TaxRegime::PersonaMoralGeneral => {
                must_be_operating_profit(
                    self.basis,
                    "persona_moral_general can only use operating_profit",
                )?;
                let rate_bp = self.rate_bp.unwrap_or(PERSONA_MORAL_RATE_BP);
                Ok(IsrConfig {
                    regime: self.regime,
                    rate_bp: Some(check_rate(rate_bp)?),
                    basis: Some(IsrBasis::OperatingProfit),
                })
            }
            TaxRegime::Custom => {
                let rate_bp = self
                    .rate_bp
                    .ok_or_else(|| invalid("custom requires a rate"))?;
                let basis = self
                    .basis
                    .ok_or_else(|| invalid("custom requires a basis"))?;
                Ok(IsrConfig {
                    regime: self.regime,
                    rate_bp: Some(check_rate(rate_bp)?),
                    basis: Some(basis),
                })
            }
        }
    }
}

/// The RESICO persona fisica monthly table (LISR art. 113-E): the upper limit of each bracket
/// in centavos of monthly cash income without VAT, inclusive, and its rate in basis points
/// (1.00 %, 1.10 %, 1.50 %, 2.00 %, 2.50 %). The rate applies to the **whole** monthly amount,
/// not only to the part inside the bracket. The last limit, 3 500 000 pesos, is also the yearly
/// RESICO ceiling, so a month over it means the taxpayer no longer qualifies.
///
/// Pending verification against the official text before release.
pub const RESICO_PF_BRACKETS: [(i64, u32); 5] = [
    (2_500_000, 100),
    (5_000_000, 110),
    (8_333_333, 150),
    (20_833_333, 200),
    (350_000_000, 250),
];

/// The rate used for a month whose income is over the last bracket.
const RESICO_ABOVE_LIMIT_RATE_BP: u32 = RESICO_PF_BRACKETS[RESICO_PF_BRACKETS.len() - 1].1;

/// `amount * rate_bp / 10 000` rounded half away from zero, for a non-negative `amount`. The
/// product is computed in `i128`, and a result that does not fit in an `i64` (only possible with
/// a rate over 100 %) saturates at `i64::MAX`.
fn rate_amount(amount: i64, rate_bp: u32) -> i64 {
    let product = i128::from(amount) * i128::from(rate_bp);
    i64::try_from((product + 5_000) / 10_000).unwrap_or(i64::MAX)
}

/// The RESICO tax of one month of cash income (centavos, without VAT), and whether the income
/// is over the last bracket.
///
/// An income of 0 or less pays nothing. Over the last limit the tax still uses the last rate
/// (2.50 %) and the flag is `true`, so the report can warn that the taxpayer no longer qualifies.
pub fn resico_month(income: i64) -> (i64, bool) {
    if income <= 0 {
        return (0, false);
    }
    match RESICO_PF_BRACKETS
        .iter()
        .find(|(up_to, _)| income <= *up_to)
    {
        Some(&(_, rate_bp)) => (rate_amount(income, rate_bp), false),
        None => (rate_amount(income, RESICO_ABOVE_LIMIT_RATE_BP), true),
    }
}

/// An estimate of the ISR for a period. It is an estimate for the owner's information, not a
/// tax calculation to file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IsrEstimate {
    pub regime: TaxRegime,
    /// The amount the estimate was computed on, never negative: revenue or operating profit
    /// (a loss counts as 0) for the rate-based regimes, the cash income of the months with
    /// income for RESICO.
    pub basis_amount: i64,
    /// The rate used, `None` for RESICO, whose rate depends on the month.
    pub rate_bp: Option<u32>,
    pub amount: i64,
    /// Some month of a RESICO estimate was over the last bracket.
    pub exceeds_resico_limit: bool,
}

/// The ISR estimate for a period, or `None` when the regime is `none`.
///
/// - `resico_pf`: the sum of [`resico_month`] over `cash_income_by_month`, one entry per calendar
///   month with that month's cash income without VAT (the range only identifies the month and is
///   not read). `revenue` and `operating_profit` are not used.
/// - The other regimes: `max(0, basis) * rate_bp / 10 000` rounded half away from zero, where the
///   basis is `revenue` or `operating_profit` as the config says. A loss estimates 0.
///
/// `config` is expected to come from [`IsrConfig::validate`]. A rate-based config without a rate
/// or a basis gives `None` rather than a guess. Sums and products never overflow: they saturate
/// at `i64::MAX`.
pub fn estimate_isr(
    config: &IsrConfig,
    revenue: i64,
    operating_profit: i64,
    cash_income_by_month: &[(DateRange, i64)],
) -> Option<IsrEstimate> {
    match config.regime {
        TaxRegime::None => None,
        TaxRegime::ResicoPf => {
            let mut estimate = IsrEstimate {
                regime: config.regime,
                basis_amount: 0,
                rate_bp: None,
                amount: 0,
                exceeds_resico_limit: false,
            };
            for &(_, income) in cash_income_by_month {
                let (tax, exceeds) = resico_month(income);
                estimate.basis_amount = estimate.basis_amount.saturating_add(income.max(0));
                estimate.amount = estimate.amount.saturating_add(tax);
                estimate.exceeds_resico_limit |= exceeds;
            }
            Some(estimate)
        }
        TaxRegime::ActividadEmpresarial | TaxRegime::PersonaMoralGeneral | TaxRegime::Custom => {
            let rate_bp = config.rate_bp?;
            let basis_amount = match config.basis? {
                IsrBasis::Income => revenue,
                IsrBasis::OperatingProfit => operating_profit,
            }
            .max(0);
            Some(IsrEstimate {
                regime: config.regime,
                basis_amount,
                rate_bp: Some(rate_bp),
                amount: rate_amount(basis_amount, rate_bp),
                exceeds_resico_limit: false,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use chrono::NaiveDate;

    use super::*;

    fn mxn() -> Currency {
        Currency::parse("MXN").unwrap()
    }

    fn usd() -> Currency {
        Currency::parse("USD").unwrap()
    }

    fn config(regime: TaxRegime, rate_bp: Option<u32>, basis: Option<IsrBasis>) -> IsrConfig {
        IsrConfig {
            regime,
            rate_bp,
            basis,
        }
    }

    fn month(m: u32) -> DateRange {
        let from = NaiveDate::from_ymd_opt(2027, m, 1).unwrap();
        let to = NaiveDate::from_ymd_opt(2027, m, 28).unwrap();
        DateRange::new(from, to).unwrap()
    }

    fn rejected(result: Result<IsrConfig, CoreError>) -> bool {
        matches!(result, Err(CoreError::InvalidTaxRegime(_)))
    }

    #[test]
    fn regime_validation() {
        let off = config(TaxRegime::None, None, None);
        assert_eq!(off.validate(mxn()), Ok(off));
        assert_eq!(off.validate(usd()), Ok(off));
        assert!(rejected(
            config(TaxRegime::None, Some(3000), None).validate(mxn())
        ));
        assert!(rejected(
            config(TaxRegime::None, None, Some(IsrBasis::Income)).validate(mxn())
        ));

        let resico = config(TaxRegime::ResicoPf, None, None);
        assert_eq!(resico.validate(mxn()), Ok(resico));
        assert!(rejected(resico.validate(usd())));
        assert!(rejected(
            config(TaxRegime::ResicoPf, Some(100), None).validate(mxn())
        ));
        assert!(rejected(
            config(TaxRegime::ResicoPf, None, Some(IsrBasis::Income)).validate(mxn())
        ));

        let business = config(
            TaxRegime::ActividadEmpresarial,
            Some(3000),
            Some(IsrBasis::OperatingProfit),
        );
        assert_eq!(
            config(TaxRegime::ActividadEmpresarial, Some(3000), None).validate(usd()),
            Ok(business)
        );
        assert!(rejected(
            config(TaxRegime::ActividadEmpresarial, None, None).validate(mxn())
        ));
        for rate in [0, 10_001, u32::MAX] {
            assert!(rejected(
                config(TaxRegime::ActividadEmpresarial, Some(rate), None).validate(mxn())
            ));
        }
        for rate in [1, 10_000] {
            assert_eq!(
                config(TaxRegime::ActividadEmpresarial, Some(rate), None)
                    .validate(mxn())
                    .unwrap()
                    .rate_bp,
                Some(rate)
            );
        }
        assert!(rejected(
            config(
                TaxRegime::ActividadEmpresarial,
                Some(3000),
                Some(IsrBasis::Income)
            )
            .validate(mxn())
        ));
        assert_eq!(
            config(
                TaxRegime::ActividadEmpresarial,
                Some(3000),
                Some(IsrBasis::OperatingProfit)
            )
            .validate(mxn()),
            Ok(business)
        );

        let moral = config(
            TaxRegime::PersonaMoralGeneral,
            Some(3000),
            Some(IsrBasis::OperatingProfit),
        );
        assert_eq!(
            config(TaxRegime::PersonaMoralGeneral, None, None).validate(mxn()),
            Ok(moral)
        );
        assert_eq!(
            config(TaxRegime::PersonaMoralGeneral, Some(2500), None).validate(mxn()),
            Ok(config(
                TaxRegime::PersonaMoralGeneral,
                Some(2500),
                Some(IsrBasis::OperatingProfit)
            ))
        );
        for rate in [0, 10_001] {
            assert!(rejected(
                config(TaxRegime::PersonaMoralGeneral, Some(rate), None).validate(mxn())
            ));
        }
        assert!(rejected(
            config(TaxRegime::PersonaMoralGeneral, None, Some(IsrBasis::Income)).validate(mxn())
        ));
        assert_eq!(
            config(
                TaxRegime::PersonaMoralGeneral,
                None,
                Some(IsrBasis::OperatingProfit)
            )
            .validate(mxn()),
            Ok(moral)
        );
        assert_eq!(
            config(
                TaxRegime::PersonaMoralGeneral,
                Some(2500),
                Some(IsrBasis::OperatingProfit)
            )
            .validate(mxn())
            .unwrap()
            .rate_bp,
            Some(2500)
        );

        for basis in [IsrBasis::Income, IsrBasis::OperatingProfit] {
            let custom = config(TaxRegime::Custom, Some(2800), Some(basis));
            assert_eq!(custom.validate(mxn()), Ok(custom));
            assert_eq!(custom.validate(usd()), Ok(custom));
            assert!(rejected(
                config(TaxRegime::Custom, None, Some(basis)).validate(mxn())
            ));
            for rate in [0, 10_001] {
                assert!(rejected(
                    config(TaxRegime::Custom, Some(rate), Some(basis)).validate(mxn())
                ));
            }
            for rate in [1, 10_000] {
                assert!(
                    config(TaxRegime::Custom, Some(rate), Some(basis))
                        .validate(mxn())
                        .is_ok()
                );
            }
        }
        assert!(rejected(
            config(TaxRegime::Custom, Some(2800), None).validate(mxn())
        ));
        assert!(rejected(
            config(TaxRegime::Custom, None, None).validate(mxn())
        ));
    }

    #[test]
    fn validation_is_idempotent() {
        let rates = [
            None,
            Some(1),
            Some(2500),
            Some(10_000),
            Some(0),
            Some(10_001),
        ];
        let bases = [
            None,
            Some(IsrBasis::Income),
            Some(IsrBasis::OperatingProfit),
        ];
        let mut accepted = 0;
        for regime in TaxRegime::ALL {
            for rate_bp in rates {
                for basis in bases {
                    for base in [mxn(), usd()] {
                        let input = config(*regime, rate_bp, basis);
                        if let Ok(normalised) = input.validate(base) {
                            accepted += 1;
                            assert_eq!(
                                normalised.validate(base),
                                Ok(normalised),
                                "{input:?} against {}",
                                base.code()
                            );
                        }
                    }
                }
            }
        }
        assert!(accepted > 20);
    }

    #[test]
    fn validation_errors_name_the_rule() {
        let CoreError::InvalidTaxRegime(reason) = config(TaxRegime::ResicoPf, None, None)
            .validate(usd())
            .unwrap_err()
        else {
            panic!("expected InvalidTaxRegime");
        };
        assert_eq!(reason, "resico_pf requires MXN as the base currency");
    }

    #[test]
    fn regime_keys_round_trip() {
        let keys: Vec<&str> = TaxRegime::ALL.iter().map(TaxRegime::key).collect();
        assert_eq!(
            keys,
            [
                "none",
                "resico_pf",
                "actividad_empresarial",
                "persona_moral_general",
                "custom"
            ]
        );
        for regime in TaxRegime::ALL {
            assert_eq!(TaxRegime::from_key(regime.key()), Some(*regime));
        }
        assert_eq!(TaxRegime::from_key("None"), None);
        assert_eq!(TaxRegime::from_key(""), None);
        assert_eq!(TaxRegime::from_key("resico"), None);
    }

    #[test]
    fn basis_keys_are_stable_and_round_trip() {
        let keys: Vec<&str> = IsrBasis::ALL.iter().map(IsrBasis::key).collect();
        assert_eq!(keys, ["income", "operating_profit"]);
        for basis in IsrBasis::ALL {
            assert_eq!(IsrBasis::from_key(basis.key()), Some(*basis));
            let json = serde_json::to_string(basis).unwrap();
            assert_eq!(json, format!("\"{}\"", basis.key()));
        }
        assert_eq!(IsrBasis::from_key("Income"), None);
        assert_eq!(IsrBasis::from_key(""), None);
        assert_eq!(IsrBasis::from_key("profit"), None);
    }

    #[test]
    fn serde_forms_equal_the_keys() {
        for regime in TaxRegime::ALL {
            let json = serde_json::to_string(regime).unwrap();
            assert_eq!(json, format!("\"{}\"", regime.key()));
            let back: TaxRegime = serde_json::from_str(&json).unwrap();
            assert_eq!(back, *regime);
        }
        assert!(serde_json::from_str::<TaxRegime>("\"ResicoPf\"").is_err());
        assert_eq!(
            serde_json::to_string(&IsrBasis::OperatingProfit).unwrap(),
            "\"operating_profit\""
        );
        assert_eq!(
            serde_json::from_str::<IsrBasis>("\"income\"").unwrap(),
            IsrBasis::Income
        );
        assert!(serde_json::from_str::<IsrBasis>("\"Income\"").is_err());
    }

    #[test]
    fn config_reads_missing_options_as_none() {
        let parsed: IsrConfig = serde_json::from_str(r#"{"regime":"resico_pf"}"#).unwrap();
        assert_eq!(parsed, config(TaxRegime::ResicoPf, None, None));
        let parsed: IsrConfig =
            serde_json::from_str(r#"{"regime":"custom","rate_bp":3000,"basis":"income"}"#).unwrap();
        assert_eq!(
            parsed,
            config(TaxRegime::Custom, Some(3000), Some(IsrBasis::Income))
        );
    }

    fn ensure_listed(regime: TaxRegime) -> usize {
        match regime {
            TaxRegime::None => 0,
            TaxRegime::ResicoPf => 1,
            TaxRegime::ActividadEmpresarial => 2,
            TaxRegime::PersonaMoralGeneral => 3,
            TaxRegime::Custom => 4,
        }
    }

    #[test]
    fn all_lists_every_variant_in_declaration_order() {
        for (position, regime) in TaxRegime::ALL.iter().enumerate() {
            assert_eq!(
                ensure_listed(*regime),
                position,
                "{} is out of order",
                regime.key()
            );
        }
        let probe = serde_json::from_str::<TaxRegime>("\"no_such_regime\"").unwrap_err();
        let message = probe.to_string();
        let declared: HashSet<&str> = message
            .split_once("expected one of ")
            .expect("serde lists the declared variants")
            .1
            .split('`')
            .skip(1)
            .step_by(2)
            .collect();
        let listed: HashSet<&str> = TaxRegime::ALL.iter().map(|r| r.key()).collect();
        assert_eq!(declared, listed, "TaxRegime::ALL misses a variant");
    }

    #[test]
    fn resico_brackets_are_inclusive() {
        assert_eq!(resico_month(2_500_000), (25_000, false));
        assert_eq!(resico_month(2_500_001), (27_500, false));
        assert_eq!(resico_month(5_000_000), (55_000, false));
        assert_eq!(resico_month(5_000_001), (75_000, false));
        assert_eq!(resico_month(6_000_000), (90_000, false));
        assert_eq!(resico_month(8_333_333), (125_000, false));
        assert_eq!(resico_month(8_333_334), (166_667, false));
        assert_eq!(resico_month(20_833_333), (416_667, false));
        assert_eq!(resico_month(20_833_334), (520_833, false));
        assert_eq!(resico_month(350_000_000), (8_750_000, false));
        assert_eq!(resico_month(350_000_001), (8_750_000, true));
        assert_eq!(resico_month(400_000_000), (10_000_000, true));
        assert_eq!(resico_month(0), (0, false));
        assert_eq!(resico_month(-1), (0, false));
        assert_eq!(resico_month(i64::MIN), (0, false));
        assert_eq!(resico_month(1), (0, false));
        assert_eq!(resico_month(50), (1, false));
    }

    #[test]
    fn resico_does_not_overflow_on_huge_income() {
        let (tax, exceeds) = resico_month(i64::MAX);
        assert!(exceeds);
        assert_eq!(tax, 230_584_300_921_369_395);
    }

    #[test]
    fn resico_quarter_sums_months() {
        let config = config(TaxRegime::ResicoPf, None, None);
        let months = [
            (month(1), 2_000_000),
            (month(2), 6_000_000),
            (month(3), 2_500_000),
        ];
        let estimate = estimate_isr(&config, 123, 456, &months).unwrap();
        assert_eq!(
            estimate,
            IsrEstimate {
                regime: TaxRegime::ResicoPf,
                basis_amount: 10_500_000,
                rate_bp: None,
                amount: 135_000,
                exceeds_resico_limit: false,
            }
        );
    }

    #[test]
    fn resico_flags_any_month_over_the_limit() {
        let config = config(TaxRegime::ResicoPf, None, None);
        let months = [(month(1), 2_000_000), (month(2), 400_000_000)];
        let estimate = estimate_isr(&config, 0, 0, &months).unwrap();
        assert_eq!(estimate.amount, 20_000 + 10_000_000);
        assert!(estimate.exceeds_resico_limit);
    }

    #[test]
    fn resico_ignores_months_without_income() {
        let config = config(TaxRegime::ResicoPf, None, None);
        let months = [(month(1), -500_000), (month(2), 0), (month(3), 2_000_000)];
        let estimate = estimate_isr(&config, 0, 0, &months).unwrap();
        assert_eq!(estimate.amount, 20_000);
        assert_eq!(estimate.basis_amount, 2_000_000);
        assert_eq!(estimate_isr(&config, 0, 0, &[]).map(|e| e.amount), Some(0));
    }

    #[test]
    fn resico_sum_saturates_instead_of_overflowing() {
        let config = config(TaxRegime::ResicoPf, None, None);
        let months = vec![(month(1), i64::MAX); 100];
        let estimate = estimate_isr(&config, 0, 0, &months).unwrap();
        assert_eq!(estimate.amount, i64::MAX);
        assert_eq!(estimate.basis_amount, i64::MAX);
        assert!(estimate.exceeds_resico_limit);
    }

    #[test]
    fn custom_on_operating_profit() {
        let config = config(
            TaxRegime::Custom,
            Some(3000),
            Some(IsrBasis::OperatingProfit),
        );
        let estimate = estimate_isr(&config, 1_000_000, 370_000, &[]).unwrap();
        assert_eq!(
            estimate,
            IsrEstimate {
                regime: TaxRegime::Custom,
                basis_amount: 370_000,
                rate_bp: Some(3000),
                amount: 111_000,
                exceeds_resico_limit: false,
            }
        );
    }

    #[test]
    fn custom_on_income_uses_revenue() {
        let config = config(TaxRegime::Custom, Some(250), Some(IsrBasis::Income));
        let estimate = estimate_isr(&config, 1_000_000, 370_000, &[(month(1), 9)]).unwrap();
        assert_eq!(estimate.basis_amount, 1_000_000);
        assert_eq!(estimate.amount, 25_000);
        assert_eq!(estimate.rate_bp, Some(250));
    }

    #[test]
    fn validated_business_regimes_estimate_on_operating_profit() {
        for regime in [
            TaxRegime::ActividadEmpresarial,
            TaxRegime::PersonaMoralGeneral,
        ] {
            let validated = config(regime, Some(3000), None).validate(mxn()).unwrap();
            let estimate = estimate_isr(&validated, 1_000_000, 370_000, &[]).unwrap();
            assert_eq!(estimate.regime, regime);
            assert_eq!(estimate.basis_amount, 370_000);
            assert_eq!(estimate.amount, 111_000);
        }
        let moral = config(TaxRegime::PersonaMoralGeneral, None, None)
            .validate(mxn())
            .unwrap();
        assert_eq!(
            estimate_isr(&moral, 0, 200_000, &[]).unwrap().amount,
            60_000
        );
    }

    #[test]
    fn operating_loss_estimates_zero() {
        let config = config(
            TaxRegime::Custom,
            Some(3000),
            Some(IsrBasis::OperatingProfit),
        );
        let estimate = estimate_isr(&config, 1_000_000, -50_000, &[]).unwrap();
        assert_eq!(estimate.amount, 0);
        assert_eq!(estimate.basis_amount, 0);
        assert!(!estimate.exceeds_resico_limit);
        let on_income = IsrConfig {
            basis: Some(IsrBasis::Income),
            ..config
        };
        assert_eq!(estimate_isr(&on_income, -10, 500, &[]).unwrap().amount, 0);
    }

    #[test]
    fn estimate_rounds_half_away_from_zero() {
        let config = config(TaxRegime::Custom, Some(1000), Some(IsrBasis::Income));
        assert_eq!(estimate_isr(&config, 5, 0, &[]).unwrap().amount, 1);
        assert_eq!(estimate_isr(&config, 4, 0, &[]).unwrap().amount, 0);
        assert_eq!(estimate_isr(&config, 14, 0, &[]).unwrap().amount, 1);
        assert_eq!(estimate_isr(&config, 15, 0, &[]).unwrap().amount, 2);
        assert_eq!(estimate_isr(&config, 12_345, 0, &[]).unwrap().amount, 1_235);
    }

    #[test]
    fn estimate_does_not_overflow() {
        let full = IsrConfig {
            regime: TaxRegime::Custom,
            rate_bp: Some(10_000),
            basis: Some(IsrBasis::Income),
        };
        assert_eq!(
            estimate_isr(&full, i64::MAX, 0, &[]).unwrap().amount,
            i64::MAX
        );
        let wild = IsrConfig {
            rate_bp: Some(u32::MAX),
            ..full
        };
        assert_eq!(
            estimate_isr(&wild, i64::MAX, 0, &[]).unwrap().amount,
            i64::MAX
        );
    }

    #[test]
    fn none_is_off() {
        let off = config(TaxRegime::None, None, None);
        assert_eq!(
            estimate_isr(&off, 1_000_000, 370_000, &[(month(1), 5_000_000)]),
            None
        );
    }

    #[test]
    fn a_rate_based_config_that_was_not_normalised_gives_no_estimate() {
        for config in [
            config(TaxRegime::Custom, None, Some(IsrBasis::Income)),
            config(TaxRegime::Custom, Some(3000), None),
            config(TaxRegime::ActividadEmpresarial, Some(3000), None),
            config(
                TaxRegime::ActividadEmpresarial,
                None,
                Some(IsrBasis::OperatingProfit),
            ),
            config(TaxRegime::PersonaMoralGeneral, None, None),
        ] {
            assert_eq!(estimate_isr(&config, 1_000_000, 370_000, &[]), None);
        }
    }
}
