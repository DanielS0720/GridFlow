//! The fixed texts of the reports in Spanish and English (spec §16: a static table, no i18n
//! library). Names the user typed (categories, products, contacts, the business) are never
//! translated and never come from here.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// The language of a report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    Es,
    En,
}

impl Lang {
    /// Every language, Spanish first.
    pub const ALL: &'static [Lang] = &[Lang::Es, Lang::En];

    /// The stable code: `es` or `en`, as stored in `settings.report_language`.
    pub fn key(&self) -> &'static str {
        match self {
            Lang::Es => "es",
            Lang::En => "en",
        }
    }

    /// The inverse of [`Lang::key`].
    pub fn from_key(key: &str) -> Option<Lang> {
        Lang::ALL.iter().copied().find(|lang| lang.key() == key)
    }
}

/// Every fixed text a report shows: titles, statement lines and Sankey nodes, column headers,
/// tax regimes and notes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Label {
    IncomeStatementTitle,
    ExpensesTitle,
    SalesTitle,
    InventoryTitle,
    VatTitle,
    ReceivablesTitle,
    PayablesTitle,
    MoneyAccountsTitle,
    FixedAssetsTitle,
    Revenue,
    OtherIncome,
    NetLoss,
    CostOfSales,
    GrossProfit,
    Shrinkage,
    OperatingExpenses,
    OperatingProfit,
    Depreciation,
    OtherExpenses,
    ProfitBeforeTax,
    IncomeTax,
    IncomeTaxRecorded,
    EstimatedIncomeTax,
    NetProfit,
    Uncategorized,
    OtherUncategorized,
    /// The "Otros" Sankey node of small categories (D7-C). `{n}` stands for how many it holds;
    /// see [`crate::reports::node_label`].
    OtherCategories,
    FxGain,
    FxLoss,
    ColumnItem,
    ColumnAmount,
    ColumnMargin,
    ColumnShare,
    ColumnPrevious,
    ColumnLastYear,
    ColumnChange,
    RegimeNone,
    RegimeResicoPf,
    RegimeActividadEmpresarial,
    RegimePersonaMoralGeneral,
    RegimeCustom,
    NoteIsrEstimate,
    NoteIsrRecordedInformative,
    NoteIsrConfigInvalid,
    NoteUnpostedDepreciation,
    NoteSankeyUnavailable,
    SankeyTooLarge,
    NoData,
    NoProduct,
    VatPayable,
    VatInFavour,
    VatZero,
    NoContact,
    UnclassifiedAdjustments,
    BucketNotDue,
    BucketD1To30,
    BucketD31To60,
    BucketD61To90,
    BucketOver90,
    BucketNoDueDate,
    AssetActive,
    AssetDisposed,
    AssetFullyDepreciated,
    NoteSankeyTooManyCategories,
    PdfGeneratedBy,
    PdfPage,
    PdfPageOf,
    PdfGeneratedOn,
    PdfTaxId,
    PdfKeyFigures,
    PdfFlow,
    PdfNotes,
    PdfAsOf,
    PackageTitle,
    PdfByLevel,
    TotalExpenses,
    ColumnShareOfTotal,
    Totals,
    PdfByCategory,
    PdfByProduct,
    ColumnCategory,
    ColumnProduct,
    ColumnQuantity,
    ColumnCost,
    ColumnSku,
    ColumnOnHand,
    ColumnUnitCost,
    ColumnValue,
    InventoryValue,
    PdfStock,
    KindResale,
    KindRawMaterial,
    KindFinishedGood,
    KindService,
    ColumnDate,
    ColumnCostOut,
    ColumnValueIn,
    VatOutputCollected,
    VatInputPaid,
    ColumnNet,
    ColumnStatus,
    ColumnMonth,
    PdfByMonth,
    PdfPending,
    VatOutputPending,
    VatInputPending,
    ColumnAgeing,
    ColumnItems,
    ColumnContact,
    ColumnDueDate,
    ColumnDaysOverdue,
    ColumnCurrency,
    ColumnOutstanding,
    ColumnOutstandingBase,
    PdfByAgeing,
    PdfByContact,
    PdfOpenItems,
    TotalOutstanding,
    ColumnAccount,
    ColumnOpening,
    ColumnInflows,
    ColumnOutflows,
    ColumnClosing,
    ColumnClosingBase,
    PdfBalances,
    PdfMovements,
    ColumnKind,
    ColumnMemo,
    NoteMovementsTruncated,
    ColumnFixedAsset,
    ColumnAcquired,
    ColumnAccumulated,
    ColumnBookValue,
    ColumnDepreciationInPeriod,
    TotalCost,
    AssetComputer,
    AssetFurniture,
    AssetMachinery,
    AssetVehicle,
    AssetOther,
    OpOpening,
    OpPurchase,
    OpSale,
    OpExpense,
    OpCollection,
    OpPayment,
    OpTransfer,
    OpOwnerContribution,
    OpOwnerWithdrawal,
    OpInventoryAdjustment,
    OpCustomerReturn,
    OpSupplierReturn,
    OpSaleDiscount,
    OpPurchaseDiscount,
    OpAssetPurchase,
    OpAssetDisposal,
    OpCancellation,
    OpProduction,
    OpCostCorrection,
}

impl Label {
    /// Every label, in declaration order.
    pub const ALL: &'static [Label] = &[
        Label::IncomeStatementTitle,
        Label::ExpensesTitle,
        Label::SalesTitle,
        Label::InventoryTitle,
        Label::VatTitle,
        Label::ReceivablesTitle,
        Label::PayablesTitle,
        Label::MoneyAccountsTitle,
        Label::FixedAssetsTitle,
        Label::Revenue,
        Label::OtherIncome,
        Label::NetLoss,
        Label::CostOfSales,
        Label::GrossProfit,
        Label::Shrinkage,
        Label::OperatingExpenses,
        Label::OperatingProfit,
        Label::Depreciation,
        Label::OtherExpenses,
        Label::ProfitBeforeTax,
        Label::IncomeTax,
        Label::IncomeTaxRecorded,
        Label::EstimatedIncomeTax,
        Label::NetProfit,
        Label::Uncategorized,
        Label::OtherUncategorized,
        Label::OtherCategories,
        Label::FxGain,
        Label::FxLoss,
        Label::ColumnItem,
        Label::ColumnAmount,
        Label::ColumnMargin,
        Label::ColumnShare,
        Label::ColumnPrevious,
        Label::ColumnLastYear,
        Label::ColumnChange,
        Label::RegimeNone,
        Label::RegimeResicoPf,
        Label::RegimeActividadEmpresarial,
        Label::RegimePersonaMoralGeneral,
        Label::RegimeCustom,
        Label::NoteIsrEstimate,
        Label::NoteIsrRecordedInformative,
        Label::NoteIsrConfigInvalid,
        Label::NoteUnpostedDepreciation,
        Label::NoteSankeyUnavailable,
        Label::SankeyTooLarge,
        Label::NoData,
        Label::NoProduct,
        Label::VatPayable,
        Label::VatInFavour,
        Label::VatZero,
        Label::NoContact,
        Label::UnclassifiedAdjustments,
        Label::BucketNotDue,
        Label::BucketD1To30,
        Label::BucketD31To60,
        Label::BucketD61To90,
        Label::BucketOver90,
        Label::BucketNoDueDate,
        Label::AssetActive,
        Label::AssetDisposed,
        Label::AssetFullyDepreciated,
        Label::NoteSankeyTooManyCategories,
        Label::PdfGeneratedBy,
        Label::PdfPage,
        Label::PdfPageOf,
        Label::PdfGeneratedOn,
        Label::PdfTaxId,
        Label::PdfKeyFigures,
        Label::PdfFlow,
        Label::PdfNotes,
        Label::PdfAsOf,
        Label::PackageTitle,
        Label::PdfByLevel,
        Label::TotalExpenses,
        Label::ColumnShareOfTotal,
        Label::Totals,
        Label::PdfByCategory,
        Label::PdfByProduct,
        Label::ColumnCategory,
        Label::ColumnProduct,
        Label::ColumnQuantity,
        Label::ColumnCost,
        Label::ColumnSku,
        Label::ColumnOnHand,
        Label::ColumnUnitCost,
        Label::ColumnValue,
        Label::InventoryValue,
        Label::PdfStock,
        Label::KindResale,
        Label::KindRawMaterial,
        Label::KindFinishedGood,
        Label::KindService,
        Label::ColumnDate,
        Label::ColumnCostOut,
        Label::ColumnValueIn,
        Label::VatOutputCollected,
        Label::VatInputPaid,
        Label::ColumnNet,
        Label::ColumnStatus,
        Label::ColumnMonth,
        Label::PdfByMonth,
        Label::PdfPending,
        Label::VatOutputPending,
        Label::VatInputPending,
        Label::ColumnAgeing,
        Label::ColumnItems,
        Label::ColumnContact,
        Label::ColumnDueDate,
        Label::ColumnDaysOverdue,
        Label::ColumnCurrency,
        Label::ColumnOutstanding,
        Label::ColumnOutstandingBase,
        Label::PdfByAgeing,
        Label::PdfByContact,
        Label::PdfOpenItems,
        Label::TotalOutstanding,
        Label::ColumnAccount,
        Label::ColumnOpening,
        Label::ColumnInflows,
        Label::ColumnOutflows,
        Label::ColumnClosing,
        Label::ColumnClosingBase,
        Label::PdfBalances,
        Label::PdfMovements,
        Label::ColumnKind,
        Label::ColumnMemo,
        Label::NoteMovementsTruncated,
        Label::ColumnFixedAsset,
        Label::ColumnAcquired,
        Label::ColumnAccumulated,
        Label::ColumnBookValue,
        Label::ColumnDepreciationInPeriod,
        Label::TotalCost,
        Label::AssetComputer,
        Label::AssetFurniture,
        Label::AssetMachinery,
        Label::AssetVehicle,
        Label::AssetOther,
        Label::OpOpening,
        Label::OpPurchase,
        Label::OpSale,
        Label::OpExpense,
        Label::OpCollection,
        Label::OpPayment,
        Label::OpTransfer,
        Label::OpOwnerContribution,
        Label::OpOwnerWithdrawal,
        Label::OpInventoryAdjustment,
        Label::OpCustomerReturn,
        Label::OpSupplierReturn,
        Label::OpSaleDiscount,
        Label::OpPurchaseDiscount,
        Label::OpAssetPurchase,
        Label::OpAssetDisposal,
        Label::OpCancellation,
        Label::OpProduction,
        Label::OpCostCorrection,
    ];

    /// The Spanish and the English text.
    fn texts(self) -> (&'static str, &'static str) {
        match self {
            Label::IncomeStatementTitle => ("Estado de resultados", "Income statement"),
            Label::ExpensesTitle => ("Desglose de gastos", "Expense breakdown"),
            Label::SalesTitle => (
                "Ventas por categoría y producto",
                "Sales by category and product",
            ),
            Label::InventoryTitle => ("Inventario", "Inventory"),
            Label::VatTitle => ("IVA en flujo de efectivo", "VAT, cash basis"),
            Label::ReceivablesTitle => ("Cuentas por cobrar", "Receivables"),
            Label::PayablesTitle => ("Cuentas por pagar", "Payables"),
            Label::MoneyAccountsTitle => ("Cuentas de dinero", "Money accounts"),
            Label::FixedAssetsTitle => ("Activos fijos", "Fixed assets"),
            Label::Revenue => ("Ingresos", "Revenue"),
            Label::OtherIncome => ("Otros ingresos", "Other income"),
            Label::NetLoss => ("Pérdida neta", "Net loss"),
            Label::CostOfSales => ("Costo de ventas", "Cost of sales"),
            Label::GrossProfit => ("Utilidad bruta", "Gross profit"),
            Label::Shrinkage => ("Mermas", "Shrinkage"),
            Label::OperatingExpenses => ("Gastos de operación", "Operating expenses"),
            Label::OperatingProfit => ("Utilidad de operación", "Operating profit"),
            Label::Depreciation => ("Depreciación", "Depreciation"),
            Label::OtherExpenses => ("Otros gastos", "Other expenses"),
            Label::ProfitBeforeTax => ("Utilidad antes de impuestos", "Profit before tax"),
            Label::IncomeTax => ("ISR", "Income tax"),
            Label::IncomeTaxRecorded => (
                "ISR registrado en el periodo",
                "Income tax recorded in the period",
            ),
            Label::EstimatedIncomeTax => ("ISR estimado", "Estimated income tax"),
            Label::NetProfit => ("Utilidad neta", "Net profit"),
            Label::Uncategorized => ("Sin categoría", "Uncategorized"),
            Label::OtherUncategorized => ("Otros sin categoría", "Other, uncategorized"),
            Label::OtherCategories => ("Otros ({n})", "Others ({n})"),
            Label::FxGain => ("Ganancia cambiaria", "Exchange gain"),
            Label::FxLoss => ("Pérdida cambiaria", "Exchange loss"),
            Label::ColumnItem => ("Concepto", "Item"),
            Label::ColumnAmount => ("Importe", "Amount"),
            Label::ColumnMargin => ("Margen", "Margin"),
            Label::ColumnShare => ("% de ingresos", "% of revenue"),
            Label::ColumnPrevious => ("Periodo anterior", "Previous period"),
            Label::ColumnLastYear => ("Mismo periodo del año anterior", "Same period last year"),
            Label::ColumnChange => ("Variación", "Change"),
            Label::RegimeNone => ("Sin régimen fiscal", "No tax regime"),
            Label::RegimeResicoPf => ("RESICO personas físicas", "RESICO for individuals"),
            Label::RegimeActividadEmpresarial => (
                "Actividad empresarial y profesional",
                "Business and professional activity",
            ),
            Label::RegimePersonaMoralGeneral => (
                "Persona moral, régimen general",
                "Corporation, general regime",
            ),
            Label::RegimeCustom => ("Tasa personalizada", "Custom rate"),
            Label::NoteIsrEstimate => (
                "El ISR estimado es una aproximación informativa según el régimen fiscal configurado; no es un cálculo para declarar.",
                "The estimated income tax is an informative approximation for the configured tax regime, not a figure to file.",
            ),
            Label::NoteIsrRecordedInformative => (
                "Con el ISR estimado activo, el ISR registrado en el periodo se muestra solo como dato informativo y no se resta de la utilidad neta.",
                "While the income tax estimate is on, the income tax recorded in the period is shown for information only and is not subtracted from net profit.",
            ),
            Label::NoteIsrConfigInvalid => (
                "La configuración del régimen fiscal no es válida, por lo que no se calculó el ISR estimado.",
                "The tax regime setting is not valid, so no income tax estimate was made.",
            ),
            Label::NoteUnpostedDepreciation => (
                "Incluye la depreciación de meses aún no cerrados, calculada al consultar.",
                "Includes the depreciation of months not closed yet, computed on request.",
            ),
            Label::NoteSankeyUnavailable => (
                "El diagrama de flujo no está disponible para este periodo porque algún total es negativo.",
                "The flow diagram is not available for this period because a total is negative.",
            ),
            Label::SankeyTooLarge => (
                "El diagrama de flujo tiene demasiadas categorías para esta altura; aumenta la altura.",
                "The flow diagram has too many categories for this height; increase the height.",
            ),
            Label::NoData => ("Sin datos para este periodo", "No data for this period"),
            Label::NoProduct => ("Sin producto", "No product"),
            Label::VatPayable => ("IVA a pagar", "VAT payable"),
            Label::VatInFavour => ("IVA a favor", "VAT in favour"),
            Label::VatZero => ("Sin saldo de IVA", "No VAT balance"),
            Label::NoContact => ("Sin contacto", "No contact"),
            Label::UnclassifiedAdjustments => {
                ("Ajustes sin clasificar", "Unclassified adjustments")
            }
            Label::BucketNotDue => ("Por vencer", "Not due"),
            Label::BucketD1To30 => ("Vencido de 1 a 30 días", "1 to 30 days overdue"),
            Label::BucketD31To60 => ("Vencido de 31 a 60 días", "31 to 60 days overdue"),
            Label::BucketD61To90 => ("Vencido de 61 a 90 días", "61 to 90 days overdue"),
            Label::BucketOver90 => ("Vencido más de 90 días", "Over 90 days overdue"),
            Label::BucketNoDueDate => ("Sin fecha de vencimiento", "No due date"),
            Label::AssetActive => ("Activo", "Active"),
            Label::AssetDisposed => ("Dado de baja", "Disposed"),
            Label::AssetFullyDepreciated => ("Totalmente depreciado", "Fully depreciated"),
            Label::NoteSankeyTooManyCategories => (
                "El diagrama de flujo no se incluye porque tiene demasiadas categorías para caber en la página.",
                "The flow diagram is left out because it has too many categories to fit on the page.",
            ),
            Label::PdfGeneratedBy => ("Generado por GridFlow", "Generated by GridFlow"),
            Label::PdfPage => ("página", "page"),
            Label::PdfPageOf => ("de", "of"),
            Label::PdfGeneratedOn => ("Generado el", "Generated on"),
            Label::PdfTaxId => ("RFC", "Tax ID"),
            Label::PdfKeyFigures => ("Indicadores clave", "Key figures"),
            Label::PdfFlow => ("Flujo de resultados", "Flow of results"),
            Label::PdfNotes => ("Notas", "Notes"),
            Label::PdfAsOf => ("al", "as of"),
            Label::PackageTitle => ("Paquete de reportes", "Report package"),
            Label::PdfByLevel => ("Por nivel y categoría", "By level and category"),
            Label::TotalExpenses => ("Total de gastos", "Total expenses"),
            Label::ColumnShareOfTotal => ("% del total", "% of total"),
            Label::Totals => ("Totales", "Totals"),
            Label::PdfByCategory => ("Por categoría", "By category"),
            Label::PdfByProduct => ("Por producto", "By product"),
            Label::ColumnCategory => ("Categoría", "Category"),
            Label::ColumnProduct => ("Producto", "Product"),
            Label::ColumnQuantity => ("Cantidad", "Quantity"),
            Label::ColumnCost => ("Costo", "Cost"),
            Label::ColumnSku => ("Código", "SKU"),
            Label::ColumnOnHand => ("Existencia", "On hand"),
            Label::ColumnUnitCost => ("Costo unitario", "Unit cost"),
            Label::ColumnValue => ("Valor", "Value"),
            Label::InventoryValue => ("Valor del inventario", "Inventory value"),
            Label::PdfStock => ("Existencias", "Stock"),
            Label::KindResale => ("Mercancía de reventa", "Resale goods"),
            Label::KindRawMaterial => ("Materias primas", "Raw materials"),
            Label::KindFinishedGood => ("Productos terminados", "Finished goods"),
            Label::KindService => ("Servicios", "Services"),
            Label::ColumnDate => ("Fecha", "Date"),
            Label::ColumnCostOut => ("Costo de salida", "Cost out"),
            Label::ColumnValueIn => ("Valor de entrada", "Value in"),
            Label::VatOutputCollected => ("IVA cobrado", "VAT collected"),
            Label::VatInputPaid => ("IVA pagado", "VAT paid"),
            Label::ColumnNet => ("Neto", "Net"),
            Label::ColumnStatus => ("Estado", "Status"),
            Label::ColumnMonth => ("Mes", "Month"),
            Label::PdfByMonth => ("Por mes", "By month"),
            Label::PdfPending => ("Pendiente", "Pending"),
            Label::VatOutputPending => (
                "IVA de ventas pendiente de cobro",
                "VAT on sales not collected yet",
            ),
            Label::VatInputPending => (
                "IVA de compras y gastos pendiente de pago",
                "VAT on purchases and expenses not paid yet",
            ),
            Label::ColumnAgeing => ("Antigüedad", "Ageing"),
            Label::ColumnItems => ("Partidas", "Items"),
            Label::ColumnContact => ("Contacto", "Contact"),
            Label::ColumnDueDate => ("Vencimiento", "Due date"),
            Label::ColumnDaysOverdue => ("Días vencido", "Days overdue"),
            Label::ColumnCurrency => ("Moneda", "Currency"),
            Label::ColumnOutstanding => ("Saldo", "Outstanding"),
            Label::ColumnOutstandingBase => ("Saldo en moneda base", "Outstanding, base currency"),
            Label::PdfByAgeing => ("Por antigüedad", "By ageing"),
            Label::PdfByContact => ("Por contacto", "By contact"),
            Label::PdfOpenItems => ("Partidas abiertas", "Open items"),
            Label::TotalOutstanding => ("Total pendiente", "Total outstanding"),
            Label::ColumnAccount => ("Cuenta", "Account"),
            Label::ColumnOpening => ("Saldo inicial", "Opening balance"),
            Label::ColumnInflows => ("Entradas", "Inflows"),
            Label::ColumnOutflows => ("Salidas", "Outflows"),
            Label::ColumnClosing => ("Saldo final", "Closing balance"),
            Label::ColumnClosingBase => (
                "Saldo final en moneda base",
                "Closing balance, base currency",
            ),
            Label::PdfBalances => ("Saldos", "Balances"),
            Label::PdfMovements => ("Movimientos", "Movements"),
            Label::ColumnKind => ("Tipo", "Kind"),
            Label::ColumnMemo => ("Descripción", "Description"),
            Label::NoteMovementsTruncated => (
                "La lista de movimientos se limita a los primeros 1,000 del periodo; los saldos y los flujos están completos.",
                "The movement lists stop at the first 1,000 movements of the period; the balances and flows are complete.",
            ),
            Label::ColumnFixedAsset => ("Activo fijo", "Fixed asset"),
            Label::ColumnAcquired => ("Adquisición", "Acquired"),
            Label::ColumnAccumulated => ("Depreciación acumulada", "Accumulated depreciation"),
            Label::ColumnBookValue => ("Valor en libros", "Book value"),
            Label::ColumnDepreciationInPeriod => {
                ("Depreciación del periodo", "Depreciation in the period")
            }
            Label::TotalCost => ("Costo total", "Total cost"),
            Label::AssetComputer => ("Equipo de cómputo", "Computer equipment"),
            Label::AssetFurniture => (
                "Mobiliario y equipo de oficina",
                "Furniture and office equipment",
            ),
            Label::AssetMachinery => ("Maquinaria y equipo", "Machinery and equipment"),
            Label::AssetVehicle => ("Equipo de transporte", "Vehicles"),
            Label::AssetOther => ("Otros activos", "Other assets"),
            Label::OpOpening => ("Apertura", "Opening"),
            Label::OpPurchase => ("Compra", "Purchase"),
            Label::OpSale => ("Venta", "Sale"),
            Label::OpExpense => ("Gasto", "Expense"),
            Label::OpCollection => ("Cobro", "Collection"),
            Label::OpPayment => ("Pago", "Payment"),
            Label::OpTransfer => ("Transferencia", "Transfer"),
            Label::OpOwnerContribution => ("Aportación del dueño", "Owner contribution"),
            Label::OpOwnerWithdrawal => ("Retiro del dueño", "Owner withdrawal"),
            Label::OpInventoryAdjustment => ("Ajuste de inventario", "Inventory adjustment"),
            Label::OpCustomerReturn => ("Devolución de cliente", "Customer return"),
            Label::OpSupplierReturn => ("Devolución a proveedor", "Supplier return"),
            Label::OpSaleDiscount => ("Descuento en venta", "Sale discount"),
            Label::OpPurchaseDiscount => ("Descuento en compra", "Purchase discount"),
            Label::OpAssetPurchase => ("Compra de activo fijo", "Asset purchase"),
            Label::OpAssetDisposal => ("Baja de activo fijo", "Asset disposal"),
            Label::OpCancellation => ("Cancelación", "Cancellation"),
            Label::OpProduction => ("Producción", "Production"),
            Label::OpCostCorrection => ("Corrección de costo", "Cost correction"),
        }
    }
}

/// The text of `label` in `lang`.
pub fn text(lang: Lang, label: Label) -> &'static str {
    let (es, en) = label.texts();
    match lang {
        Lang::Es => es,
        Lang::En => en,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn every_label_has_both_languages() {
        for lang in Lang::ALL {
            let mut seen = HashSet::new();
            for label in Label::ALL {
                let found = text(*lang, *label);
                assert!(!found.trim().is_empty(), "{lang:?} {label:?}");
                assert!(seen.insert(found), "{lang:?} repeats {found:?}");
            }
        }
        for label in Label::ALL {
            assert_ne!(
                text(Lang::Es, *label),
                text(Lang::En, *label),
                "{label:?} is not translated"
            );
        }
    }

    #[test]
    fn labels_are_listed_once() {
        let unique: HashSet<Label> = Label::ALL.iter().copied().collect();
        assert_eq!(unique.len(), Label::ALL.len());
    }

    #[test]
    fn sankey_and_statement_names() {
        assert_eq!(
            text(Lang::Es, Label::OtherUncategorized),
            "Otros sin categoría"
        );
        assert_eq!(
            text(Lang::En, Label::OtherUncategorized),
            "Other, uncategorized"
        );
        assert_eq!(text(Lang::Es, Label::OtherCategories), "Otros ({n})");
        assert_eq!(text(Lang::En, Label::OtherCategories), "Others ({n})");
        assert_eq!(
            text(Lang::Es, Label::ProfitBeforeTax),
            "Utilidad antes de impuestos"
        );
        assert_eq!(text(Lang::En, Label::ProfitBeforeTax), "Profit before tax");
        assert_eq!(text(Lang::Es, Label::EstimatedIncomeTax), "ISR estimado");
        assert_eq!(text(Lang::En, Label::NetLoss), "Net loss");
        assert_eq!(text(Lang::Es, Label::NoProduct), "Sin producto");
        assert_eq!(text(Lang::Es, Label::VatPayable), "IVA a pagar");
        assert_eq!(text(Lang::Es, Label::VatInFavour), "IVA a favor");
        assert_eq!(text(Lang::En, Label::VatInFavour), "VAT in favour");
    }

    #[test]
    fn languages_round_trip() {
        for lang in Lang::ALL {
            assert_eq!(Lang::from_key(lang.key()), Some(*lang));
        }
        assert_eq!(Lang::from_key("fr"), None);
        assert_eq!(Lang::from_key("ES"), None);
    }
}
