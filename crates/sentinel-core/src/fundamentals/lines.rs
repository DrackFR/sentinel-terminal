//! The two frozen line maps of the `FA` statements (vertical slice 2 brief §1).
//!
//! - **US:** a priority list of `us-gaap` tags; per period, the first tag with a value
//!   wins (so a tag switch, e.g. `SalesRevenueNet` → `RevenueFromContract…`, keeps the
//!   older periods on the older tag).
//! - **BR (CVM):** a value is taken only when the account code **and** the normalized
//!   description ([`normalize_description`]) both match (SPEC-0029 §4.3.2). This rejects
//!   bank and insurer plans, whose codes reuse the same numbers with other meanings,
//!   with no plan-detection heuristic. The CVM literals are confirmed against the real
//!   archives in the BR PR; a mismatch there is fixed by a spec amendment, not by
//!   loosening the guard.

use super::{Fact, IssuerId};

/// `taxonomy` of every CVM statement row.
pub const CVM_TAXONOMY: &str = "cvm";
/// `taxonomy` of the US-GAAP facts.
pub const US_GAAP_TAXONOMY: &str = "us-gaap";
/// `taxonomy` of the EDGAR document-and-entity facts (`dei:*`).
pub const DEI_TAXONOMY: &str = "dei";
/// Preferred `consolidation` of a CVM row; `ind` is used only when no `con` row exists.
pub const CONSOLIDATED: &str = "con";
/// `dei` tag of the shares outstanding on the cover page.
pub const DEI_SHARES_OUTSTANDING: &str = "EntityCommonStockSharesOutstanding";

/// Market of an issuer, from its registry scheme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Market {
    /// SEC registrant (EDGAR, `sec_cik`).
    Us,
    /// CVM registrant (CVM Dados Abertos, `cnpj`).
    Br,
}

impl Market {
    #[must_use]
    pub fn of(issuer: &IssuerId) -> Self {
        match issuer {
            IssuerId::SecCik(_) => Self::Us,
            IssuerId::Cnpj(_) => Self::Br,
        }
    }

    /// The frozen `source` literal of the market's connector.
    #[must_use]
    pub fn source(self) -> &'static str {
        match self {
            Self::Us => "sec_edgar",
            Self::Br => "cvm_dados_abertos",
        }
    }
}

/// The three statements of `FA`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Statement {
    Income,
    Balance,
    CashFlow,
}

/// Flow (a period sum) or stock (a balance at an instant).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Flow,
    Stock,
}

/// What the value measures; selects the EDGAR unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueUnit {
    Currency,
    PerShare,
    Shares,
}

impl ValueUnit {
    /// EDGAR `unit` of a USD filer for this value.
    #[must_use]
    pub fn us_unit(self) -> &'static str {
        match self {
            Self::Currency => "USD",
            Self::PerShare => "USD/shares",
            Self::Shares => "shares",
        }
    }

    /// Year-to-date differencing and Q4 derivation apply (shares are never differenced).
    #[must_use]
    pub fn differenced(self) -> bool {
        !matches!(self, Self::Shares)
    }
}

/// Every line of the three statements (and one hidden helper).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Line {
    Revenue,
    CostOfRevenue,
    GrossProfit,
    ResearchAndDevelopment,
    SellingGeneralAdministrative,
    OperatingExpensesNet,
    OperatingIncome,
    FinancialResult,
    PretaxIncome,
    IncomeTax,
    NetIncome,
    NetIncomeParent,
    EpsBasic,
    EpsDiluted,
    DilutedShares,
    Cash,
    CurrentAssets,
    TotalAssets,
    CurrentLiabilities,
    /// BR helper for the derived total liabilities (2.02); never displayed.
    NoncurrentLiabilities,
    TotalLiabilities,
    DebtCurrent,
    DebtNoncurrent,
    TotalEquity,
    OperatingCashFlow,
    InvestingCashFlow,
    FinancingCashFlow,
    Capex,
    FreeCashFlow,
    DividendsPaid,
}

/// How a derived line combines two other lines of the same period.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Derivation {
    Sum(Line, Line),
    Difference(Line, Line),
}

/// The US mapping of a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsMap {
    /// `us-gaap` tags in priority order.
    Tags(&'static [&'static str]),
    Derived(Derivation),
    /// Not shown for US issuers.
    Absent,
}

/// The CVM mapping of a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrMap {
    /// Account code and accepted normalized descriptions.
    Account {
        code: &'static str,
        descriptions: &'static [&'static str],
    },
    /// EPS of the listing's share class: a direct child of `parent` whose normalized
    /// description is the class (`on`, `pn`, …), e.g. `3.99.01.02` "PN".
    EpsByClass {
        parent: &'static str,
    },
    Derived(Derivation),
    /// Shown with no value ("—") for B3 issuers.
    NotCaptured,
    /// Not shown for B3 issuers.
    Absent,
}

/// One frozen line definition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineDef {
    pub line: Line,
    /// Stable id in `fa.statements.line_id`.
    pub id: &'static str,
    pub statement: Statement,
    pub kind: Kind,
    pub unit: ValueUnit,
    pub label_us: &'static str,
    pub label_br: &'static str,
    pub us: UsMap,
    pub br: BrMap,
    /// `false` only for helper lines.
    pub displayed: bool,
}

impl LineDef {
    #[must_use]
    pub fn label(&self, market: Market) -> &'static str {
        match market {
            Market::Us => self.label_us,
            Market::Br => self.label_br,
        }
    }

    /// Shown in `FA` for this market.
    #[must_use]
    pub fn shown(&self, market: Market) -> bool {
        self.displayed
            && match market {
                Market::Us => !matches!(self.us, UsMap::Absent),
                Market::Br => !matches!(self.br, BrMap::Absent),
            }
    }
}

const fn def(
    line: Line,
    id: &'static str,
    (statement, kind, unit): (Statement, Kind, ValueUnit),
    labels: (&'static str, &'static str),
    us: UsMap,
    br: BrMap,
) -> LineDef {
    LineDef {
        line,
        id,
        statement,
        kind,
        unit,
        label_us: labels.0,
        label_br: labels.1,
        us,
        br,
        displayed: !matches!(line, Line::NoncurrentLiabilities),
    }
}

const fn account(code: &'static str, descriptions: &'static [&'static str]) -> BrMap {
    BrMap::Account { code, descriptions }
}

use Kind::{Flow, Stock};
use Statement::{Balance, CashFlow, Income};
use ValueUnit::{Currency, PerShare, Shares};

/// The frozen map, in display order. Changing it needs a brief/spec amendment.
pub const LINES: &[LineDef] = &[
    def(
        Line::Revenue,
        "revenue",
        (Income, Flow, Currency),
        ("Revenue", "Revenue"),
        UsMap::Tags(&[
            "RevenueFromContractWithCustomerExcludingAssessedTax",
            "Revenues",
            "SalesRevenueNet",
        ]),
        account("3.01", &["receita de venda de bens e/ou servicos"]),
    ),
    def(
        Line::CostOfRevenue,
        "cost_of_revenue",
        (Income, Flow, Currency),
        ("Cost of revenue", "Cost of revenue"),
        UsMap::Tags(&["CostOfGoodsAndServicesSold", "CostOfRevenue"]),
        account("3.02", &["custo dos bens e/ou servicos vendidos"]),
    ),
    def(
        Line::GrossProfit,
        "gross_profit",
        (Income, Flow, Currency),
        ("Gross profit", "Gross profit"),
        UsMap::Tags(&["GrossProfit"]),
        account("3.03", &["resultado bruto"]),
    ),
    def(
        Line::ResearchAndDevelopment,
        "research_and_development",
        (Income, Flow, Currency),
        ("R&D", "R&D"),
        UsMap::Tags(&["ResearchAndDevelopmentExpense"]),
        BrMap::Absent,
    ),
    def(
        Line::SellingGeneralAdministrative,
        "sga",
        (Income, Flow, Currency),
        ("SG&A", "SG&A"),
        UsMap::Tags(&["SellingGeneralAndAdministrativeExpense"]),
        BrMap::Absent,
    ),
    def(
        Line::OperatingExpensesNet,
        "operating_expenses_net",
        (Income, Flow, Currency),
        ("Operating exp. net", "Operating exp. net"),
        UsMap::Absent,
        account("3.04", &["despesas/receitas operacionais"]),
    ),
    def(
        Line::OperatingIncome,
        "operating_income",
        (Income, Flow, Currency),
        ("Operating income (EBIT)", "Operating income (EBIT)"),
        UsMap::Tags(&["OperatingIncomeLoss"]),
        account(
            "3.05",
            &["resultado antes do resultado financeiro e dos tributos"],
        ),
    ),
    def(
        Line::FinancialResult,
        "financial_result",
        (Income, Flow, Currency),
        ("Financial result", "Financial result"),
        UsMap::Absent,
        account("3.06", &["resultado financeiro"]),
    ),
    def(
        Line::PretaxIncome,
        "pretax_income",
        (Income, Flow, Currency),
        ("Pretax income", "Pretax income"),
        UsMap::Tags(&[
            "IncomeLossFromContinuingOperationsBeforeIncomeTaxesExtraordinaryItemsNoncontrollingInterest",
            "IncomeLossFromContinuingOperationsBeforeIncomeTaxesMinorityInterestAndIncomeLossFromEquityMethodInvestments",
        ]),
        account("3.07", &["resultado antes dos tributos sobre o lucro"]),
    ),
    def(
        Line::IncomeTax,
        "income_tax",
        (Income, Flow, Currency),
        ("Income tax", "Income tax"),
        UsMap::Tags(&["IncomeTaxExpenseBenefit"]),
        account(
            "3.08",
            &["imposto de renda e contribuicao social sobre o lucro"],
        ),
    ),
    def(
        Line::NetIncome,
        "net_income",
        (Income, Flow, Currency),
        ("Net income", "Net income"),
        // `ProfitLoss` includes noncontrolling interests; a filer without them tags only
        // `NetIncomeLoss`, which is then the same amount.
        UsMap::Tags(&["ProfitLoss", "NetIncomeLoss"]),
        account(
            "3.11",
            &[
                "lucro/prejuizo consolidado do periodo",
                "lucro/prejuizo do periodo",
            ],
        ),
    ),
    def(
        Line::NetIncomeParent,
        "net_income_parent",
        (Income, Flow, Currency),
        ("Net income to parent", "Net income to parent"),
        UsMap::Tags(&["NetIncomeLoss"]),
        account("3.11.01", &["atribuido a socios da empresa controladora"]),
    ),
    def(
        Line::EpsBasic,
        "eps_basic",
        (Income, Flow, PerShare),
        ("EPS basic", "EPS basic"),
        UsMap::Tags(&["EarningsPerShareBasic"]),
        BrMap::EpsByClass { parent: "3.99.01" },
    ),
    def(
        Line::EpsDiluted,
        "eps_diluted",
        (Income, Flow, PerShare),
        ("EPS diluted", "EPS diluted"),
        UsMap::Tags(&["EarningsPerShareDiluted"]),
        BrMap::EpsByClass { parent: "3.99.02" },
    ),
    def(
        Line::DilutedShares,
        "diluted_shares",
        (Income, Flow, Shares),
        ("Diluted shares", "Diluted shares"),
        UsMap::Tags(&["WeightedAverageNumberOfDilutedSharesOutstanding"]),
        BrMap::Absent,
    ),
    def(
        Line::Cash,
        "cash",
        (Balance, Stock, Currency),
        ("Cash & equivalents", "Cash & equivalents"),
        UsMap::Tags(&["CashAndCashEquivalentsAtCarryingValue"]),
        account("1.01.01", &["caixa e equivalentes de caixa"]),
    ),
    def(
        Line::CurrentAssets,
        "current_assets",
        (Balance, Stock, Currency),
        ("Current assets", "Current assets"),
        UsMap::Tags(&["AssetsCurrent"]),
        account("1.01", &["ativo circulante"]),
    ),
    def(
        Line::TotalAssets,
        "total_assets",
        (Balance, Stock, Currency),
        ("Total assets", "Total assets"),
        UsMap::Tags(&["Assets"]),
        account("1", &["ativo total"]),
    ),
    def(
        Line::CurrentLiabilities,
        "current_liabilities",
        (Balance, Stock, Currency),
        ("Current liabilities", "Current liabilities"),
        UsMap::Tags(&["LiabilitiesCurrent"]),
        account("2.01", &["passivo circulante"]),
    ),
    def(
        Line::NoncurrentLiabilities,
        "noncurrent_liabilities",
        (Balance, Stock, Currency),
        ("Non-current liabilities", "Non-current liabilities"),
        UsMap::Absent,
        account("2.02", &["passivo nao circulante"]),
    ),
    def(
        Line::TotalLiabilities,
        "total_liabilities",
        (Balance, Stock, Currency),
        ("Total liabilities", "Total liabilities"),
        UsMap::Tags(&["Liabilities"]),
        BrMap::Derived(Derivation::Sum(
            Line::CurrentLiabilities,
            Line::NoncurrentLiabilities,
        )),
    ),
    def(
        Line::DebtCurrent,
        "debt_current",
        (Balance, Stock, Currency),
        ("Debt, current", "Debt, current"),
        UsMap::Tags(&["LongTermDebtCurrent"]),
        account("2.01.04", &["emprestimos e financiamentos"]),
    ),
    def(
        Line::DebtNoncurrent,
        "debt_noncurrent",
        (Balance, Stock, Currency),
        ("Debt, non-current", "Debt, non-current"),
        UsMap::Tags(&["LongTermDebtNoncurrent"]),
        account("2.02.01", &["emprestimos e financiamentos"]),
    ),
    def(
        Line::TotalEquity,
        "total_equity",
        (Balance, Stock, Currency),
        ("Total equity", "Total equity"),
        UsMap::Tags(&["StockholdersEquity"]),
        account(
            "2.03",
            &["patrimonio liquido consolidado", "patrimonio liquido"],
        ),
    ),
    def(
        Line::OperatingCashFlow,
        "cfo",
        (CashFlow, Flow, Currency),
        ("Cash from operations", "Cash from operations"),
        UsMap::Tags(&["NetCashProvidedByUsedInOperatingActivities"]),
        account("6.01", &["caixa liquido atividades operacionais"]),
    ),
    def(
        Line::InvestingCashFlow,
        "cfi",
        (CashFlow, Flow, Currency),
        ("Cash from investing", "Cash from investing"),
        UsMap::Tags(&["NetCashProvidedByUsedInInvestingActivities"]),
        account("6.02", &["caixa liquido atividades de investimento"]),
    ),
    def(
        Line::FinancingCashFlow,
        "cff",
        (CashFlow, Flow, Currency),
        ("Cash from financing", "Cash from financing"),
        UsMap::Tags(&["NetCashProvidedByUsedInFinancingActivities"]),
        account("6.03", &["caixa liquido atividades de financiamento"]),
    ),
    def(
        Line::Capex,
        "capex",
        (CashFlow, Flow, Currency),
        ("Capex", "Capex"),
        UsMap::Tags(&["PaymentsToAcquirePropertyPlantAndEquipment"]),
        BrMap::NotCaptured,
    ),
    def(
        Line::FreeCashFlow,
        "fcf",
        (CashFlow, Flow, Currency),
        ("Free cash flow", "Free cash flow"),
        UsMap::Derived(Derivation::Difference(Line::OperatingCashFlow, Line::Capex)),
        BrMap::NotCaptured,
    ),
    def(
        Line::DividendsPaid,
        "dividends_paid",
        (CashFlow, Flow, Currency),
        ("Dividends paid", "Dividends paid"),
        UsMap::Tags(&["PaymentsOfDividends"]),
        BrMap::Absent,
    ),
];

/// The frozen definition of `line`.
#[must_use]
pub fn line_def(line: Line) -> &'static LineDef {
    // Every variant has exactly one entry (asserted by a unit test); the fallback is
    // unreachable and keeps this function total without a panic.
    LINES
        .iter()
        .find(|def| def.line == line)
        .unwrap_or(&LINES[0])
}

/// Case-folds, strips Portuguese accents and collapses whitespace (SPEC-0029 §4.3.2).
#[must_use]
pub fn normalize_description(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for word in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        for c in word.chars().flat_map(char::to_lowercase) {
            out.push(match c {
                'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
                'é' | 'è' | 'ê' | 'ë' => 'e',
                'í' | 'ì' | 'î' | 'ï' => 'i',
                'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
                'ú' | 'ù' | 'û' | 'ü' => 'u',
                'ç' => 'c',
                'ñ' => 'n',
                other => other,
            });
        }
    }
    out
}

/// Whether a stored fact is a value of `def` for `market` (tag, or code **and**
/// description). `share_class` selects the CVM EPS sub-account. A US match also
/// requires the line's USD unit; the rank is the tag's priority (0 is best).
#[must_use]
pub fn match_rank(
    def: &LineDef,
    market: Market,
    fact: &Fact,
    share_class: Option<&str>,
) -> Option<usize> {
    match market {
        Market::Us => match def.us {
            UsMap::Tags(tags) if fact.taxonomy == US_GAAP_TAXONOMY => {
                if fact.unit != def.unit.us_unit() {
                    return None;
                }
                tags.iter().position(|tag| *tag == fact.concept)
            }
            _ => None,
        },
        Market::Br => {
            if fact.taxonomy != CVM_TAXONOMY {
                return None;
            }
            let description = normalize_description(fact.concept_label.as_deref()?);
            match def.br {
                BrMap::Account { code, descriptions } => (fact.concept == code
                    && descriptions.contains(&description.as_str()))
                .then_some(0),
                BrMap::EpsByClass { parent } => {
                    let class = normalize_description(share_class?);
                    let child = fact.concept.strip_prefix(parent)?.strip_prefix('.')?;
                    (!child.is_empty()
                        && child.bytes().all(|b| b.is_ascii_digit())
                        && description == class)
                        .then_some(0)
                }
                _ => None,
            }
        }
    }
}

/// Whether the issuer's facts use a layout this slice maps:
/// - US: at least one `us-gaap` fact in `USD` (IFRS/20-F and non-USD filers fail);
/// - BR: at least one revenue fact (`3.01`) passing the code **and** description guard
///   (bank and insurer plans fail).
#[must_use]
pub fn layout_supported(market: Market, facts: &[Fact]) -> bool {
    match market {
        Market::Us => facts
            .iter()
            .any(|fact| fact.taxonomy == US_GAAP_TAXONOMY && fact.unit == "USD"),
        Market::Br => {
            let revenue = line_def(Line::Revenue);
            facts
                .iter()
                .any(|fact| match_rank(revenue, Market::Br, fact, None).is_some())
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn every_line_has_exactly_one_definition() {
        for def in LINES {
            assert_eq!(LINES.iter().filter(|d| d.line == def.line).count(), 1);
            assert_eq!(LINES.iter().filter(|d| d.id == def.id).count(), 1);
            assert_eq!(line_def(def.line).id, def.id);
        }
        assert_eq!(LINES.len(), 30);
    }

    #[test]
    fn descriptions_normalize_case_accents_and_spaces() {
        assert_eq!(
            normalize_description("  Receita de Venda de Bens e/ou  Serviços "),
            "receita de venda de bens e/ou servicos"
        );
        assert_eq!(
            normalize_description("Imposto de Renda e Contribuição Social sobre o Lucro"),
            "imposto de renda e contribuicao social sobre o lucro"
        );
        assert_eq!(
            normalize_description("Patrimônio Líquido Consolidado"),
            "patrimonio liquido consolidado"
        );
    }
}
