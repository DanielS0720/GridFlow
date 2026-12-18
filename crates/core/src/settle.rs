use crate::{CoreError, share_amount};

/// What is still open on a receivable or payable: the amount in the document currency, the base
/// value it is carried at, and the VAT still pending on it in base currency.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenBalance {
    pub outstanding: i64,
    pub outstanding_base: i64,
    pub vat_pending_base: i64,
}

/// One payment or collection against an [`OpenBalance`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settlement {
    pub amount: i64,
    pub carrying_base: i64,
    pub vat_base: i64,
    pub after: OpenBalance,
}

/// Settles `amount` of `balance`: how much of the base carrying value and of the pending base
/// VAT that payment clears, and what stays open.
///
/// `0 < amount <= balance.outstanding` is required, else [`CoreError::InvalidAmount`]. Settling
/// the whole `outstanding` clears the base values exactly; any other amount takes
/// [`share_amount`]`(value, amount, outstanding)` of each, so settling in steps adds up to the
/// original values. Arithmetic that does not fit is [`CoreError::Overflow`].
pub fn settle(balance: OpenBalance, amount: i64) -> Result<Settlement, CoreError> {
    if amount <= 0 || amount > balance.outstanding {
        return Err(CoreError::InvalidAmount);
    }
    let (carrying_base, vat_base) = if amount == balance.outstanding {
        (balance.outstanding_base, balance.vat_pending_base)
    } else {
        (
            share_amount(balance.outstanding_base, amount, balance.outstanding)?,
            share_amount(balance.vat_pending_base, amount, balance.outstanding)?,
        )
    };
    Ok(Settlement {
        amount,
        carrying_base,
        vat_base,
        after: OpenBalance {
            outstanding: balance.outstanding - amount,
            outstanding_base: balance
                .outstanding_base
                .checked_sub(carrying_base)
                .ok_or(CoreError::Overflow)?,
            vat_pending_base: balance
                .vat_pending_base
                .checked_sub(vat_base)
                .ok_or(CoreError::Overflow)?,
        },
    })
}

/// Splits `paid_base`, a value in the base currency, over parts in proportion to `amounts`.
///
/// Each part but the last is [`share_amount`] of what is still unassigned over the amounts still
/// unassigned, so rounding is corrected as it goes and the last part takes exactly what is left:
/// the parts always add up to `paid_base`. `paid_base` may have any sign and need not match the
/// sum of `amounts` (a foreign payment can be worth more or less in base currency than the
/// document it settles).
///
/// An empty slice or an amount that is not positive is [`CoreError::InvalidAmount`]; sums that do
/// not fit are [`CoreError::Overflow`].
pub fn split_paid(paid_base: i64, amounts: &[i64]) -> Result<Vec<i64>, CoreError> {
    if amounts.is_empty() || amounts.iter().any(|amount| *amount <= 0) {
        return Err(CoreError::InvalidAmount);
    }
    let mut whole_left = amounts
        .iter()
        .try_fold(0_i64, |sum, amount| sum.checked_add(*amount))
        .ok_or(CoreError::Overflow)?;
    let mut paid_left = paid_base;
    let mut parts = Vec::with_capacity(amounts.len());
    for amount in amounts {
        let part = share_amount(paid_left, *amount, whole_left)?;
        paid_left = paid_left.checked_sub(part).ok_or(CoreError::Overflow)?;
        whole_left -= amount;
        parts.push(part);
    }
    Ok(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn balance() -> OpenBalance {
        OpenBalance {
            outstanding: 11_600,
            outstanding_base: 200_000,
            vat_pending_base: 27_586,
        }
    }

    const ZERO: OpenBalance = OpenBalance {
        outstanding: 0,
        outstanding_base: 0,
        vat_pending_base: 0,
    };

    #[test]
    fn settle_full_amount_clears_everything() {
        let settlement = settle(balance(), 11_600).unwrap();
        assert_eq!(settlement.amount, 11_600);
        assert_eq!(settlement.carrying_base, 200_000);
        assert_eq!(settlement.vat_base, 27_586);
        assert_eq!(settlement.after, ZERO);
    }

    #[test]
    fn settle_partial_prorates() {
        let first = settle(balance(), 5800).unwrap();
        assert_eq!(first.carrying_base, 100_000);
        assert_eq!(first.vat_base, 13_793);
        assert_eq!(
            first.after,
            OpenBalance {
                outstanding: 5800,
                outstanding_base: 100_000,
                vat_pending_base: 13_793,
            }
        );
        let second = settle(first.after, 5800).unwrap();
        assert_eq!(second.carrying_base, 100_000);
        assert_eq!(second.vat_base, 13_793);
        assert_eq!(second.after, ZERO);
        assert_eq!(first.carrying_base + second.carrying_base, 200_000);
        assert_eq!(first.vat_base + second.vat_base, 27_586);
    }

    #[test]
    fn settle_rejects_zero_negative_and_over() {
        for amount in [0, -1, 11_601] {
            assert_eq!(
                settle(balance(), amount),
                Err(CoreError::InvalidAmount),
                "{amount}"
            );
        }
        assert_eq!(settle(ZERO, 1), Err(CoreError::InvalidAmount));
    }

    #[test]
    fn settle_in_uneven_steps_never_leaks_base_cents() {
        let mut open = OpenBalance {
            outstanding: 3,
            outstanding_base: 100,
            vat_pending_base: 16,
        };
        let mut carrying = 0;
        let mut vat = 0;
        for _ in 0..3 {
            let settlement = settle(open, 1).unwrap();
            carrying += settlement.carrying_base;
            vat += settlement.vat_base;
            open = settlement.after;
        }
        assert_eq!((carrying, vat), (100, 16));
        assert_eq!(open, ZERO);
    }

    #[test]
    fn settle_with_a_foreign_document_and_a_smaller_base_value() {
        let open = OpenBalance {
            outstanding: 1000,
            outstanding_base: 17_250,
            vat_pending_base: 2379,
        };
        let settlement = settle(open, 400).unwrap();
        assert_eq!(settlement.carrying_base, 6900);
        assert_eq!(settlement.vat_base, 952);
        assert_eq!(
            settlement.after,
            OpenBalance {
                outstanding: 600,
                outstanding_base: 10_350,
                vat_pending_base: 1427,
            }
        );
    }

    #[test]
    fn settle_with_no_vat_pending_leaves_zero_vat() {
        let open = OpenBalance {
            outstanding: 100,
            outstanding_base: 100,
            vat_pending_base: 0,
        };
        let settlement = settle(open, 40).unwrap();
        assert_eq!(settlement.vat_base, 0);
        assert_eq!(settlement.after.vat_pending_base, 0);
    }

    #[test]
    fn settle_overflow_is_an_error_not_a_panic() {
        let open = OpenBalance {
            outstanding: i64::MAX,
            outstanding_base: i64::MAX,
            vat_pending_base: 0,
        };
        assert_eq!(settle(open, i64::MAX - 1), Err(CoreError::Overflow));
    }

    #[test]
    fn split_paid_gives_remainder_to_last() {
        assert_eq!(split_paid(1000, &[1, 1, 1]).unwrap(), vec![333, 334, 333]);
    }

    #[test]
    fn split_paid_with_one_part_returns_the_whole_value() {
        assert_eq!(split_paid(1234, &[50]).unwrap(), vec![1234]);
        assert_eq!(split_paid(-1234, &[50]).unwrap(), vec![-1234]);
    }

    #[test]
    fn split_paid_follows_the_proportions() {
        assert_eq!(split_paid(1000, &[1, 3]).unwrap(), vec![250, 750]);
        assert_eq!(split_paid(1000, &[3, 1]).unwrap(), vec![750, 250]);
        assert_eq!(split_paid(0, &[5, 7]).unwrap(), vec![0, 0]);
    }

    #[test]
    fn split_paid_works_when_paid_is_larger_or_smaller_than_the_document() {
        assert_eq!(split_paid(1500, &[100, 300]).unwrap(), vec![375, 1125]);
        assert_eq!(split_paid(300, &[100, 300]).unwrap(), vec![75, 225]);
        assert_eq!(
            split_paid(-1000, &[1, 1, 1]).unwrap(),
            vec![-333, -334, -333]
        );
    }

    #[test]
    fn split_paid_always_adds_up_and_stays_between_zero_and_the_total() {
        for paid in [0, 1, 7, 100, 1001, 99_999] {
            for count in [1_usize, 2, 3, 7, 11, 199] {
                let parts = split_paid(paid, &vec![1; count]).unwrap();
                assert_eq!(parts.len(), count);
                assert_eq!(parts.iter().sum::<i64>(), paid, "{paid} over {count}");
                assert!(parts.iter().all(|part| (0..=paid).contains(part)));
            }
        }
        let uneven = split_paid(1001, &[7, 1, 13, 2]).unwrap();
        assert_eq!(uneven.iter().sum::<i64>(), 1001);
    }

    #[test]
    fn split_paid_rejects_empty_and_non_positive_amounts() {
        assert_eq!(split_paid(100, &[]), Err(CoreError::InvalidAmount));
        assert_eq!(split_paid(100, &[1, 0]), Err(CoreError::InvalidAmount));
        assert_eq!(split_paid(100, &[-1, 3]), Err(CoreError::InvalidAmount));
        assert_eq!(split_paid(100, &[0]), Err(CoreError::InvalidAmount));
    }

    #[test]
    fn split_paid_overflow_is_an_error_not_a_panic() {
        assert_eq!(split_paid(100, &[i64::MAX, 1]), Err(CoreError::Overflow));
        assert_eq!(
            split_paid(i64::MAX, &[i64::MAX - 1, 1]),
            Err(CoreError::Overflow)
        );
    }
}
