use crate::dashboard::{format_currency_eur, normalize_name, resolve_worksheet};
use crate::error::AppError;
use crate::models::{ColumnType, ParsedWorksheet, WorkbookSnapshot};
use chrono::{DateTime, Utc};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::RwLock;
use tracing::{info, warn};

const DEFAULT_TCGCSV_BASE: &str = "https://tcgcsv.com/tcgplayer";
const DEFAULT_FX_URL: &str = "https://api.frankfurter.app/latest?from=USD&to=EUR";
const FALLBACK_USD_TO_EUR: f64 = 0.92;
/// Automatic -20% adjustment from US TCGCSV (TCGplayer) to approximate EU Cardmarket pricing.
pub const CARDMARKET_ADJUSTMENT_FACTOR: f64 = 0.80;
pub const CARDMARKET_DISCOUNT_PCT: f64 = 20.0;

/// Supported TCGplayer/TCGCSV categories for Archon (English singles & sealed products).
pub const SUPPORTED_GAMES: &[(i64, &str)] = &[
    (68, "One Piece"),
    (71, "Lorcana"),
    (80, "DBZ Fusion World"),
    (89, "Riftbound"),
    (3, "Pokemon"),
    (79, "Star Wars Unlimited"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedCardLink {
    pub url: String,
    pub platform_label: String,
    pub category_id: Option<i64>,
    pub tcgplayer_product_id: Option<i64>,
    pub product_query: String,
    pub set_hint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RendementLinkRow {
    pub row_index: usize,
    pub item_key: String,
    pub item_name: String,
    pub source_url: String,
    pub platform_label: String,
    pub quantity: f64,
    pub unit_cost_eur: Option<f64>,
    pub unit_cost_formatted: String,
    pub total_cost_eur: Option<f64>,
    pub total_cost_formatted: String,
    pub match_type: String, // "linked", "url_exact", "url_auto", "unmatched"
    pub match_confidence: u8,
    pub matched_product: Option<MarketProduct>,
    pub unit_tcgcsv_eur: Option<f64>,
    pub unit_tcgcsv_formatted: String,
    pub unit_market_eur: Option<f64>,
    pub unit_market_formatted: String,
    pub total_tcgcsv_eur: Option<f64>,
    pub total_tcgcsv_formatted: String,
    pub total_market_eur: Option<f64>,
    pub total_market_formatted: String,
    pub unrealized_pnl_eur: Option<f64>,
    pub unrealized_pnl_formatted: String,
    pub price_trend: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RendementMarketResponse {
    pub source_sheet: String,
    pub usd_to_eur: f64,
    pub cardmarket_discount_pct: f64,
    pub catalog_products: i64,
    pub total_links: usize,
    pub matched_links: usize,
    pub total_market_value_eur: f64,
    pub total_market_value_formatted: String,
    pub matched_cost_basis_eur: f64,
    pub matched_cost_basis_formatted: String,
    pub unrealized_pnl_eur: f64,
    pub unrealized_pnl_formatted: String,
    pub rows: Vec<RendementLinkRow>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarketGameStatus {
    pub category_id: i64,
    pub game_name: String,
    pub product_count: i64,
    pub synced_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarketStatusResponse {
    pub is_syncing: bool,
    pub progress_message: Option<String>,
    pub last_error: Option<String>,
    pub usd_to_eur: f64,
    pub fx_source: String,
    pub fx_updated_at: Option<DateTime<Utc>>,
    pub total_products: i64,
    pub games: Vec<MarketGameStatus>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarketProduct {
    pub product_id: i64,
    pub category_id: i64,
    pub game_name: String,
    pub group_id: i64,
    pub group_name: String,
    pub name: String,
    pub image_url: Option<String>,
    pub product_url: Option<String>,
    pub sub_type: String,
    pub market_price_usd: Option<f64>,
    /// Raw TCGCSV price converted to EUR before the -20% Cardmarket adjustment.
    pub tcgcsv_price_eur: Option<f64>,
    pub tcgcsv_price_eur_formatted: Option<String>,
    /// Cardmarket-adjusted EUR price (-20% from TCGCSV EUR).
    pub market_price_eur: Option<f64>,
    pub market_price_eur_formatted: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StockValuationRow {
    pub row_index: usize,
    pub item_key: String,
    pub item_name: String,
    pub quantity: f64,
    pub cost_eur: Option<f64>,
    pub cost_formatted: String,
    pub is_sold: bool,
    pub status_note: String,
    pub match_type: String, // "linked", "auto", "unmatched"
    pub match_confidence: u8,
    pub matched_product: Option<MarketProduct>,
    pub unit_tcgcsv_eur: Option<f64>,
    pub unit_tcgcsv_formatted: String,
    pub unit_market_eur: Option<f64>,
    pub unit_market_formatted: String,
    pub total_tcgcsv_eur: Option<f64>,
    pub total_tcgcsv_formatted: String,
    pub total_market_eur: Option<f64>,
    pub total_market_formatted: String,
    pub unrealized_pnl_eur: Option<f64>,
    pub unrealized_pnl_formatted: String,
    /// "higher", "lower", or "neutral" comparing corrected total market price against cost.
    pub price_trend: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StockValuationResponse {
    pub source_sheet: String,
    pub usd_to_eur: f64,
    pub cardmarket_discount_pct: f64,
    pub catalog_products: i64,
    pub total_rows: usize,
    pub in_stock_rows: usize,
    pub matched_in_stock_rows: usize,
    pub total_market_value_eur: f64,
    pub total_market_value_formatted: String,
    pub matched_cost_basis_eur: f64,
    pub matched_cost_basis_formatted: String,
    pub unrealized_pnl_eur: f64,
    pub unrealized_pnl_formatted: String,
    pub rows: Vec<StockValuationRow>,
}

#[derive(Debug, Deserialize)]
pub struct MarketSyncRequest {
    pub category_ids: Option<Vec<i64>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportedPriceLink {
    pub item_key: String,
    pub item_label: String,
    pub product_id: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PriceLinksBundle {
    pub version: u32,
    pub exported_at: DateTime<Utc>,
    pub links: Vec<ExportedPriceLink>,
}

#[derive(Debug, Deserialize)]
pub struct SavePriceLinkRequest {
    pub item_key: String,
    pub item_label: String,
    pub product_id: Option<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TcgGroupsResponse {
    results: Option<Vec<TcgGroup>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TcgGroup {
    group_id: i64,
    name: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TcgProductsResponse {
    results: Option<Vec<TcgProduct>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TcgProduct {
    product_id: i64,
    name: String,
    clean_name: Option<String>,
    image_url: Option<String>,
    url: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TcgPricesResponse {
    results: Option<Vec<TcgPrice>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TcgPrice {
    product_id: i64,
    low_price: Option<f64>,
    mid_price: Option<f64>,
    market_price: Option<f64>,
    sub_type_name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct FrankfurterResponse {
    rates: HashMap<String, f64>,
}

#[derive(Default)]
struct SyncProgress {
    message: Option<String>,
    last_error: Option<String>,
}

pub struct MarketPriceService {
    pool: SqlitePool,
    http: Client,
    tcgcsv_base: String,
    fx_url: String,
    is_syncing: AtomicBool,
    progress: RwLock<SyncProgress>,
}

impl MarketPriceService {
    pub fn new(pool: SqlitePool) -> Self {
        Self::with_endpoints(pool, DEFAULT_TCGCSV_BASE, DEFAULT_FX_URL)
    }

    pub fn with_endpoints(
        pool: SqlitePool,
        tcgcsv_base: impl Into<String>,
        fx_url: impl Into<String>,
    ) -> Self {
        let http = Client::builder()
            .timeout(Duration::from_secs(20))
            .user_agent("ArchonDashboard/1.0 (+https://github.com/kjam268/Archon)")
            .build()
            .expect("Failed to build market HTTP client");

        Self {
            pool,
            http,
            tcgcsv_base: tcgcsv_base.into().trim_end_matches('/').to_string(),
            fx_url: fx_url.into(),
            is_syncing: AtomicBool::new(false),
            progress: RwLock::new(SyncProgress::default()),
        }
    }

    pub async fn status(&self) -> Result<MarketStatusResponse, AppError> {
        let (usd_to_eur, fx_source, fx_updated_at) = self.load_fx_rate().await?;

        let meta_rows = sqlx::query(
            "SELECT category_id, game_name, product_count, synced_at FROM market_sync_meta",
        )
        .fetch_all(&self.pool)
        .await?;

        let mut by_cat: HashMap<i64, (i64, Option<DateTime<Utc>>)> = HashMap::new();
        let mut total_products = 0i64;
        for row in meta_rows {
            let cid: i64 = row.get("category_id");
            let count: i64 = row.get("product_count");
            let synced_str: String = row.get("synced_at");
            let synced_at = DateTime::parse_from_rfc3339(&synced_str)
                .ok()
                .map(|dt| dt.with_timezone(&Utc));
            by_cat.insert(cid, (count, synced_at));
            total_products += count;
        }

        let games = SUPPORTED_GAMES
            .iter()
            .map(|(cid, name)| {
                let (product_count, synced_at) = by_cat.get(cid).cloned().unwrap_or((0, None));
                MarketGameStatus {
                    category_id: *cid,
                    game_name: (*name).to_string(),
                    product_count,
                    synced_at,
                }
            })
            .collect();

        let prog = self.progress.read().await;
        Ok(MarketStatusResponse {
            is_syncing: self.is_syncing.load(Ordering::SeqCst),
            progress_message: prog.message.clone(),
            last_error: prog.last_error.clone(),
            usd_to_eur,
            fx_source,
            fx_updated_at,
            total_products,
            games,
        })
    }

    /// Starts an asynchronous background sync of the requested TCGCSV categories (or all 4 supported games).
    /// Returns `true` if a new sync started, `false` if a sync is already running.
    pub fn start_background_sync(self: &Arc<Self>, category_ids: Option<Vec<i64>>) -> bool {
        if self
            .is_syncing
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return false;
        }

        let service = Arc::clone(self);
        tokio::spawn(async move {
            let res = service.sync_catalog_now(category_ids).await;
            if let Err(err) = res {
                warn!(error = %err, "Market catalog sync failed");
                let mut prog = service.progress.write().await;
                prog.last_error = Some(err.to_string());
                prog.message = None;
            }
            service.is_syncing.store(false, Ordering::SeqCst);
        });
        true
    }

    /// Synchronously fetches USD->EUR FX rate and TCGCSV products/prices for the specified categories.
    pub async fn sync_catalog_now(&self, category_ids: Option<Vec<i64>>) -> Result<i64, AppError> {
        {
            let mut prog = self.progress.write().await;
            prog.last_error = None;
            prog.message = Some("Fetching live USD → EUR exchange rate…".to_string());
        }

        // Refresh FX rate (non-fatal if offline; falls back to cached/default)
        let _ = self.refresh_fx_rate().await;

        let targets: Vec<(i64, &str)> = match category_ids {
            Some(ids) if !ids.is_empty() => SUPPORTED_GAMES
                .iter()
                .copied()
                .filter(|(cid, _)| ids.contains(cid))
                .collect(),
            _ => SUPPORTED_GAMES.to_vec(),
        };

        let mut total_saved = 0i64;
        for (cat_id, game_name) in targets {
            let count = self.sync_single_category(cat_id, game_name).await?;
            total_saved += count;
        }

        {
            let mut prog = self.progress.write().await;
            prog.message = None;
            prog.last_error = None;
        }

        info!(
            total_products = total_saved,
            "Completed TCG market price catalog sync"
        );
        Ok(total_saved)
    }

    async fn sync_single_category(
        &self,
        category_id: i64,
        game_name: &str,
    ) -> Result<i64, AppError> {
        {
            let mut prog = self.progress.write().await;
            prog.message = Some(format!("Loading sets for {game_name}…"));
        }

        let groups_url = format!("{}/{}/groups", self.tcgcsv_base, category_id);
        let groups_resp: TcgGroupsResponse = self
            .http
            .get(&groups_url)
            .send()
            .await
            .map_err(|e| AppError::NetworkError(format!("TCGCSV groups error: {e}")))?
            .error_for_status()
            .map_err(|e| AppError::NetworkError(format!("TCGCSV groups HTTP error: {e}")))?
            .json()
            .await
            .map_err(|e| AppError::UnexpectedStructure(format!("TCGCSV groups JSON: {e}")))?;

        let groups = groups_resp.results.unwrap_or_default();
        let total_groups = groups.len();
        let now_str = Utc::now().to_rfc3339();
        let mut category_count = 0i64;

        for (idx, group) in groups.iter().enumerate() {
            {
                let mut prog = self.progress.write().await;
                prog.message = Some(format!(
                    "Syncing {game_name} ({}/{total_groups}): {}…",
                    idx + 1,
                    group.name
                ));
            }

            let products_url = format!(
                "{}/{}/{}/products",
                self.tcgcsv_base, category_id, group.group_id
            );
            let prices_url = format!(
                "{}/{}/{}/prices",
                self.tcgcsv_base, category_id, group.group_id
            );

            let (prod_res, price_res) = tokio::join!(
                self.http.get(&products_url).send(),
                self.http.get(&prices_url).send()
            );

            let Ok(prod_http) = prod_res else {
                continue;
            };
            let Ok(price_http) = price_res else {
                continue;
            };
            if !prod_http.status().is_success() || !price_http.status().is_success() {
                continue;
            }

            let products = prod_http
                .json::<TcgProductsResponse>()
                .await
                .ok()
                .and_then(|r| r.results)
                .unwrap_or_default();
            let prices = price_http
                .json::<TcgPricesResponse>()
                .await
                .ok()
                .and_then(|r| r.results)
                .unwrap_or_default();

            // Index best price per productId (prefer Normal / Holofoil / Foil with market_price)
            let mut price_map: HashMap<i64, TcgPrice> = HashMap::new();
            for p in prices {
                let effective = p.market_price.or(p.mid_price).or(p.low_price);
                if effective.is_none() {
                    continue;
                }
                let replace = match price_map.get(&p.product_id) {
                    None => true,
                    Some(existing) => {
                        let existing_is_normal = existing
                            .sub_type_name
                            .as_deref()
                            .is_some_and(|s| s.eq_ignore_ascii_case("normal"));
                        let new_is_normal = p
                            .sub_type_name
                            .as_deref()
                            .is_some_and(|s| s.eq_ignore_ascii_case("normal"));
                        (existing.market_price.is_none() && p.market_price.is_some())
                            || (!existing_is_normal && new_is_normal)
                    }
                };
                if replace {
                    price_map.insert(p.product_id, p);
                }
            }

            let mut tx = self.pool.begin().await?;
            for prod in products {
                let price_opt = price_map.get(&prod.product_id);
                let market_usd =
                    price_opt.and_then(|p| p.market_price.or(p.mid_price).or(p.low_price));
                let low_usd = price_opt.and_then(|p| p.low_price);
                let mid_usd = price_opt.and_then(|p| p.mid_price);
                let sub_type = price_opt
                    .and_then(|p| p.sub_type_name.clone())
                    .unwrap_or_else(|| "Normal".to_string());
                let clean = prod
                    .clean_name
                    .clone()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| prod.name.clone());

                sqlx::query(
                    "INSERT INTO market_catalog
                        (product_id, category_id, game_name, group_id, group_name, name, clean_name, image_url, product_url, sub_type, market_price_usd, low_price_usd, mid_price_usd, updated_at)
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                     ON CONFLICT(product_id) DO UPDATE SET
                        group_id = excluded.group_id,
                        group_name = excluded.group_name,
                        name = excluded.name,
                        clean_name = excluded.clean_name,
                        image_url = excluded.image_url,
                        product_url = excluded.product_url,
                        sub_type = excluded.sub_type,
                        market_price_usd = excluded.market_price_usd,
                        low_price_usd = excluded.low_price_usd,
                        mid_price_usd = excluded.mid_price_usd,
                        updated_at = excluded.updated_at",
                )
                .bind(prod.product_id)
                .bind(category_id)
                .bind(game_name)
                .bind(group.group_id)
                .bind(&group.name)
                .bind(&prod.name)
                .bind(&clean)
                .bind(&prod.image_url)
                .bind(&prod.url)
                .bind(&sub_type)
                .bind(market_usd)
                .bind(low_usd)
                .bind(mid_usd)
                .bind(&now_str)
                .execute(&mut *tx)
                .await?;
                category_count += 1;
            }
            tx.commit().await?;

            // Polite pause for TCGCSV rate limits
            tokio::time::sleep(Duration::from_millis(60)).await;
        }

        sqlx::query(
            "INSERT INTO market_sync_meta (category_id, game_name, product_count, synced_at)
             VALUES (?, ?, ?, ?)
             ON CONFLICT(category_id) DO UPDATE SET
                game_name = excluded.game_name,
                product_count = excluded.product_count,
                synced_at = excluded.synced_at",
        )
        .bind(category_id)
        .bind(game_name)
        .bind(category_count)
        .bind(&now_str)
        .execute(&self.pool)
        .await?;

        Ok(category_count)
    }

    async fn refresh_fx_rate(&self) -> Result<f64, AppError> {
        let resp = self
            .http
            .get(&self.fx_url)
            .send()
            .await
            .map_err(|e| AppError::NetworkError(e.to_string()))?;

        if !resp.status().is_success() {
            return Err(AppError::NetworkError(format!(
                "FX endpoint returned HTTP {}",
                resp.status()
            )));
        }

        let fx: FrankfurterResponse = resp
            .json()
            .await
            .map_err(|e| AppError::UnexpectedStructure(e.to_string()))?;

        let rate = fx
            .rates
            .get("EUR")
            .copied()
            .filter(|r| *r > 0.2 && *r < 5.0)
            .ok_or_else(|| AppError::UnexpectedStructure("EUR rate missing".to_string()))?;

        let now_str = Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT INTO market_fx (id, usd_to_eur, source, updated_at)
             VALUES (1, ?, 'ECB (Frankfurter)', ?)
             ON CONFLICT(id) DO UPDATE SET
                usd_to_eur = excluded.usd_to_eur,
                source = excluded.source,
                updated_at = excluded.updated_at",
        )
        .bind(rate)
        .bind(now_str)
        .execute(&self.pool)
        .await?;

        Ok(rate)
    }

    async fn load_fx_rate(&self) -> Result<(f64, String, Option<DateTime<Utc>>), AppError> {
        let row = sqlx::query("SELECT usd_to_eur, source, updated_at FROM market_fx WHERE id = 1")
            .fetch_optional(&self.pool)
            .await?;

        if let Some(row) = row {
            let rate: f64 = row.get("usd_to_eur");
            let source: String = row.get("source");
            let ts: String = row.get("updated_at");
            let updated_at = DateTime::parse_from_rfc3339(&ts)
                .ok()
                .map(|dt| dt.with_timezone(&Utc));
            Ok((rate, source, updated_at))
        } else {
            Ok((FALLBACK_USD_TO_EUR, "Fallback estimate".to_string(), None))
        }
    }

    /// Searches cached products across One Piece, Lorcana, DBZ Fusion World, and Riftbound.
    pub async fn search_catalog(
        &self,
        query: &str,
        category_id: Option<i64>,
        limit: i64,
    ) -> Result<Vec<MarketProduct>, AppError> {
        let (usd_to_eur, _, _) = self.load_fx_rate().await?;
        let tokens = tokenize_search_query(query);
        if tokens.is_empty() {
            return Ok(Vec::new());
        }

        let mut sql = String::from(
            "SELECT product_id, category_id, game_name, group_id, group_name, name, image_url, product_url, sub_type, market_price_usd, updated_at
             FROM market_catalog WHERE 1=1",
        );
        if category_id.is_some() {
            sql.push_str(" AND category_id = ?");
        }
        for _ in &tokens {
            sql.push_str(
                " AND (LOWER(name) LIKE ? OR LOWER(clean_name) LIKE ? OR LOWER(group_name) LIKE ?)",
            );
        }
        sql.push_str(" ORDER BY (market_price_usd IS NULL) ASC, market_price_usd DESC LIMIT ?");

        let mut q = sqlx::query(&sql);
        if let Some(cid) = category_id {
            q = q.bind(cid);
        }
        for tok in &tokens {
            let pat = format!("%{tok}%");
            q = q.bind(pat.clone()).bind(pat.clone()).bind(pat);
        }
        q = q.bind(limit.clamp(1, 50));

        let rows = q.fetch_all(&self.pool).await?;
        Ok(rows
            .into_iter()
            .map(|r| row_to_market_product(&r, usd_to_eur))
            .collect())
    }

    /// Saves or clears a local link between an inventory item name and a TCGCSV product ID.
    pub async fn save_price_link(&self, req: &SavePriceLinkRequest) -> Result<(), AppError> {
        let key = normalize_name(&req.item_key);
        if key.is_empty() {
            return Err(AppError::InvalidInput(
                "Item key cannot be empty.".to_string(),
            ));
        }

        if let Some(product_id) = req.product_id {
            let now = Utc::now().to_rfc3339();
            sqlx::query(
                "INSERT INTO stock_price_links (item_key, item_label, product_id, updated_at)
                 VALUES (?, ?, ?, ?)
                 ON CONFLICT(item_key) DO UPDATE SET
                    item_label = excluded.item_label,
                    product_id = excluded.product_id,
                    updated_at = excluded.updated_at",
            )
            .bind(&key)
            .bind(req.item_label.trim())
            .bind(product_id)
            .bind(&now)
            .execute(&self.pool)
            .await?;
        } else {
            sqlx::query("DELETE FROM stock_price_links WHERE item_key = ?")
                .bind(&key)
                .execute(&self.pool)
                .await?;
        }

        Ok(())
    }

    /// Exports all locally saved item-to-product links so a partner can import them on their machine.
    pub async fn export_price_links(&self) -> Result<PriceLinksBundle, AppError> {
        let rows = sqlx::query(
            "SELECT item_key, item_label, product_id FROM stock_price_links ORDER BY item_label ASC",
        )
        .fetch_all(&self.pool)
        .await?;

        let links = rows
            .into_iter()
            .map(|r| ExportedPriceLink {
                item_key: r.get("item_key"),
                item_label: r.get("item_label"),
                product_id: r.get("product_id"),
            })
            .collect();

        Ok(PriceLinksBundle {
            version: 1,
            exported_at: Utc::now(),
            links,
        })
    }

    /// Imports a bundle of item-to-product links exported by a partner (merges/upserts cleanly).
    pub async fn import_price_links(&self, bundle: &PriceLinksBundle) -> Result<usize, AppError> {
        let now = Utc::now().to_rfc3339();
        let mut tx = self.pool.begin().await?;
        let mut imported = 0usize;

        for link in &bundle.links {
            let key = normalize_name(&link.item_key);
            if key.is_empty() {
                continue;
            }
            sqlx::query(
                "INSERT INTO stock_price_links (item_key, item_label, product_id, updated_at)
                 VALUES (?, ?, ?, ?)
                 ON CONFLICT(item_key) DO UPDATE SET
                    item_label = excluded.item_label,
                    product_id = excluded.product_id,
                    updated_at = excluded.updated_at",
            )
            .bind(&key)
            .bind(link.item_label.trim())
            .bind(link.product_id)
            .bind(&now)
            .execute(&mut *tx)
            .await?;
            imported += 1;
        }

        tx.commit().await?;
        Ok(imported)
    }

    /// Saves or clears a manual unit market price override (in EUR) for a Stock item.
    pub async fn save_manual_price_override(
        &self,
        item_key: &str,
        unit_price_eur: Option<f64>,
    ) -> Result<(), AppError> {
        let key = normalize_name(item_key);
        if key.is_empty() {
            return Err(AppError::InvalidInput(
                "Item key cannot be empty.".to_string(),
            ));
        }
        if let Some(price) = unit_price_eur {
            if price < 0.0 || !price.is_finite() {
                return Err(AppError::InvalidInput(
                    "Market price must be a non-negative number.".to_string(),
                ));
            }
            let now = Utc::now().to_rfc3339();
            sqlx::query(
                "INSERT INTO manual_market_prices (item_key, unit_price_eur, updated_at)
                 VALUES (?, ?, ?)
                 ON CONFLICT(item_key) DO UPDATE SET
                    unit_price_eur = excluded.unit_price_eur,
                    updated_at = excluded.updated_at",
            )
            .bind(&key)
            .bind(price)
            .bind(&now)
            .execute(&self.pool)
            .await?;
        } else {
            sqlx::query("DELETE FROM manual_market_prices WHERE item_key = ?")
                .bind(&key)
                .execute(&self.pool)
                .await?;
        }
        Ok(())
    }

    pub async fn load_manual_price_overrides(&self) -> Result<HashMap<String, f64>, AppError> {
        let rows = sqlx::query("SELECT item_key, unit_price_eur FROM manual_market_prices")
            .fetch_all(&self.pool)
            .await?;
        let mut map = HashMap::new();
        for r in rows {
            map.insert(r.get("item_key"), r.get("unit_price_eur"));
        }
        Ok(map)
    }

    /// Evaluates the `Stock` worksheet (or legacy `Historique 2026`) against cached EUR market prices (-20% Cardmarket adj.),
    /// using manual links, `Lien Cardmarket` hyperlinks, and smart fuzzy matching.
    pub async fn evaluate_historique_stock(
        &self,
        snapshot: &WorkbookSnapshot,
        mapping: &HashMap<String, String>,
    ) -> Result<StockValuationResponse, AppError> {
        let ws = resolve_worksheet(snapshot, mapping, "stock")
            .or_else(|| resolve_worksheet(snapshot, mapping, "historique_2026"))
            .ok_or_else(|| AppError::WorksheetNotFound("Stock".to_string()))?;

        let (usd_to_eur, _, _) = self.load_fx_rate().await?;

        let catalog_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM market_catalog")
            .fetch_one(&self.pool)
            .await?;

        // Load user-confirmed local links
        let link_rows = sqlx::query("SELECT item_key, product_id FROM stock_price_links")
            .fetch_all(&self.pool)
            .await?;
        let mut links: HashMap<String, i64> = HashMap::new();
        for r in link_rows {
            links.insert(r.get("item_key"), r.get("product_id"));
        }

        // Load lightweight catalog index for fast in-memory matching (both fuzzy & URL slug)
        let catalog_rows = sqlx::query(
            "SELECT product_id, category_id, game_name, group_id, group_name, name, image_url, product_url, sub_type, market_price_usd, updated_at
             FROM market_catalog WHERE market_price_usd IS NOT NULL",
        )
        .fetch_all(&self.pool)
        .await?;

        let mut by_id: HashMap<i64, MarketProduct> = HashMap::new();
        let mut indexed: Vec<(MarketProduct, HashSet<String>)> =
            Vec::with_capacity(catalog_rows.len());
        let mut link_indexed: Vec<(MarketProduct, HashSet<String>, HashSet<String>)> =
            Vec::with_capacity(catalog_rows.len());
        for r in catalog_rows {
            let prod = row_to_market_product(&r, usd_to_eur);
            let name_toks = token_set(&prod.name);
            let group_toks = token_set(&prod.group_name);
            let mut combined = name_toks.clone();
            combined.extend(group_toks.iter().cloned());
            by_id.insert(prod.product_id, prod.clone());
            indexed.push((prod.clone(), combined));
            link_indexed.push((prod, name_toks, group_toks));
        }

        let col_map = detect_historique_columns(ws);

        let mut results = Vec::new();
        let mut in_stock_rows = 0usize;
        let mut matched_in_stock_rows = 0usize;
        let mut total_market_value_eur = 0.0f64;
        let mut matched_cost_basis_eur = 0.0f64;

        for (idx, row) in ws.rows.iter().enumerate() {
            let item_name = col_map
                .item_col
                .and_then(|c| row.get(c))
                .map(|cell| cell.formatted.trim().to_string())
                .unwrap_or_default();

            if item_name.is_empty() {
                continue;
            }
            let item_key = normalize_name(&item_name);
            if item_key == "total"
                || item_key.starts_with("total ")
                || item_key.starts_with("montant en stock")
            {
                continue;
            }

            let qty = col_map
                .qty_col
                .and_then(|c| row.get(c))
                .and_then(|cell| cell.as_f64())
                .filter(|v| *v > 0.0)
                .unwrap_or(1.0);

            let cost_cell = col_map.cost_col.and_then(|c| row.get(c));
            let cost_eur = cost_cell.and_then(|c| c.as_f64());
            let cost_formatted = cost_eur
                .map(format_currency_eur)
                .or_else(|| cost_cell.map(|c| c.formatted.clone()))
                .unwrap_or_else(|| "—".to_string());

            let revente_val = col_map
                .revente_col
                .and_then(|c| row.get(c))
                .map(|c| !c.is_empty())
                .unwrap_or(false);
            let sold_price_val = col_map
                .sold_price_col
                .and_then(|c| row.get(c))
                .map(|c| !c.is_empty())
                .unwrap_or(false);
            let status_note = col_map
                .note_col
                .and_then(|c| row.get(c))
                .map(|c| c.formatted.trim().to_string())
                .unwrap_or_default();

            let is_sold = revente_val
                || sold_price_val
                || normalize_name(&status_note).contains("vendu")
                || normalize_name(&status_note).contains("sold");

            // Check for Cardmarket / TCGplayer hyperlink on the row (e.g. Stock column D)
            let row_link = col_map.link_col.and_then(|c| {
                row.get(c).and_then(|cell| {
                    cell.hyperlink
                        .as_deref()
                        .and_then(parse_card_link)
                        .or_else(|| parse_card_link(cell.formatted.trim()))
                })
            });

            // Resolve product match:
            // 1. Explicit manual local link
            // 2. Exact TCGplayer product ID from hyperlink
            // 3. Cardmarket hyperlink slug match
            // 4. Smart fuzzy token match on item name
            let (match_type, match_confidence, matched_product) =
                if let Some(pid) = links.get(&item_key) {
                    if let Some(prod) = by_id.get(pid) {
                        ("linked".to_string(), 100u8, Some(prod.clone()))
                    } else if let Some(prod) = self.fetch_product_by_id(*pid, usd_to_eur).await? {
                        ("linked".to_string(), 100u8, Some(prod))
                    } else {
                        ("unmatched".to_string(), 0u8, None)
                    }
                } else if let Some(pid) = row_link.as_ref().and_then(|l| l.tcgplayer_product_id) {
                    if let Some(prod) = by_id.get(&pid) {
                        ("auto".to_string(), 100u8, Some(prod.clone()))
                    } else if let Some(prod) = self.fetch_product_by_id(pid, usd_to_eur).await? {
                        ("auto".to_string(), 100u8, Some(prod))
                    } else {
                        ("unmatched".to_string(), 0u8, None)
                    }
                } else if let Some((prod, conf)) = row_link
                    .as_ref()
                    .and_then(|l| match_from_parsed_link(l, &link_indexed))
                {
                    ("auto".to_string(), conf, Some(prod))
                } else if let Some((prod, conf)) = auto_match_item(&item_name, &indexed) {
                    ("auto".to_string(), conf, Some(prod))
                } else {
                    ("unmatched".to_string(), 0u8, None)
                };

            let unit_tcgcsv_eur = matched_product.as_ref().and_then(|p| p.tcgcsv_price_eur);
            let total_tcgcsv_eur = unit_tcgcsv_eur.map(|u| u * qty);
            let unit_market_eur = matched_product.as_ref().and_then(|p| p.market_price_eur);
            let total_market_eur = unit_market_eur.map(|u| u * qty);
            let unrealized_pnl_eur = match (total_market_eur, cost_eur) {
                (Some(mkt), Some(cost)) => Some(mkt - cost),
                _ => None,
            };
            let price_trend = match unrealized_pnl_eur {
                Some(pnl) if pnl > 0.005 => "higher".to_string(),
                Some(pnl) if pnl < -0.005 => "lower".to_string(),
                _ => "neutral".to_string(),
            };

            if !is_sold {
                in_stock_rows += 1;
                if let Some(mkt) = total_market_eur {
                    matched_in_stock_rows += 1;
                    total_market_value_eur += mkt;
                    if let Some(cost) = cost_eur {
                        matched_cost_basis_eur += cost;
                    }
                }
            }

            results.push(StockValuationRow {
                row_index: idx,
                item_key,
                item_name,
                quantity: qty,
                cost_eur,
                cost_formatted,
                is_sold,
                status_note,
                match_type,
                match_confidence,
                matched_product,
                unit_tcgcsv_eur,
                unit_tcgcsv_formatted: unit_tcgcsv_eur
                    .map(format_currency_eur)
                    .unwrap_or_else(|| "—".to_string()),
                unit_market_eur,
                unit_market_formatted: unit_market_eur
                    .map(format_currency_eur)
                    .unwrap_or_else(|| "—".to_string()),
                total_tcgcsv_eur,
                total_tcgcsv_formatted: total_tcgcsv_eur
                    .map(format_currency_eur)
                    .unwrap_or_else(|| "—".to_string()),
                total_market_eur,
                total_market_formatted: total_market_eur
                    .map(format_currency_eur)
                    .unwrap_or_else(|| "—".to_string()),
                unrealized_pnl_eur,
                unrealized_pnl_formatted: unrealized_pnl_eur
                    .map(format_currency_eur)
                    .unwrap_or_else(|| "—".to_string()),
                price_trend,
            });
        }

        let unrealized_pnl_eur = total_market_value_eur - matched_cost_basis_eur;

        Ok(StockValuationResponse {
            source_sheet: ws.meta.title.clone(),
            usd_to_eur,
            cardmarket_discount_pct: CARDMARKET_DISCOUNT_PCT,
            catalog_products: catalog_count,
            total_rows: results.len(),
            in_stock_rows,
            matched_in_stock_rows,
            total_market_value_eur,
            total_market_value_formatted: format_currency_eur(total_market_value_eur),
            matched_cost_basis_eur,
            matched_cost_basis_formatted: format_currency_eur(matched_cost_basis_eur),
            unrealized_pnl_eur,
            unrealized_pnl_formatted: format_currency_eur(unrealized_pnl_eur),
            rows: results,
        })
    }

    async fn fetch_product_by_id(
        &self,
        product_id: i64,
        usd_to_eur: f64,
    ) -> Result<Option<MarketProduct>, AppError> {
        let row = sqlx::query(
            "SELECT product_id, category_id, game_name, group_id, group_name, name, image_url, product_url, sub_type, market_price_usd, updated_at
             FROM market_catalog WHERE product_id = ?",
        )
        .bind(product_id)
        .fetch_optional(&self.pool)
        .await?;

        Ok(row.map(|r| row_to_market_product(&r, usd_to_eur)))
    }

    /// Evaluates the `Rendement` worksheet using the Cardmarket / TCGplayer links in Column 1
    /// to collect card visuals and live EUR market prices (-20% Cardmarket adjustment).
    pub async fn evaluate_rendement_links(
        &self,
        snapshot: &WorkbookSnapshot,
        mapping: &HashMap<String, String>,
    ) -> Result<RendementMarketResponse, AppError> {
        let ws = resolve_worksheet(snapshot, mapping, "rendement")
            .ok_or_else(|| AppError::WorksheetNotFound("Rendement".to_string()))?;

        let (usd_to_eur, _, _) = self.load_fx_rate().await?;
        let catalog_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM market_catalog")
            .fetch_one(&self.pool)
            .await?;

        let link_rows = sqlx::query("SELECT item_key, product_id FROM stock_price_links")
            .fetch_all(&self.pool)
            .await?;
        let mut manual_links: HashMap<String, i64> = HashMap::new();
        for r in link_rows {
            manual_links.insert(r.get("item_key"), r.get("product_id"));
        }

        let catalog_rows = sqlx::query(
            "SELECT product_id, category_id, game_name, group_id, group_name, name, image_url, product_url, sub_type, market_price_usd, updated_at
             FROM market_catalog WHERE market_price_usd IS NOT NULL",
        )
        .fetch_all(&self.pool)
        .await?;

        let mut by_id: HashMap<i64, MarketProduct> = HashMap::new();
        let mut indexed: Vec<(MarketProduct, HashSet<String>, HashSet<String>)> =
            Vec::with_capacity(catalog_rows.len());
        for r in catalog_rows {
            let prod = row_to_market_product(&r, usd_to_eur);
            let name_toks = token_set(&prod.name);
            let group_toks = token_set(&prod.group_name);
            by_id.insert(prod.product_id, prod.clone());
            indexed.push((prod, name_toks, group_toks));
        }

        // Detect columns in Rendement dynamically
        let find_col = |keywords: &[&str]| -> Option<usize> {
            ws.columns.iter().find_map(|c| {
                let norm = normalize_name(&c.name);
                if keywords.iter().any(|k| norm.contains(k)) {
                    Some(c.index)
                } else {
                    None
                }
            })
        };
        let qty_col = find_col(&["quantite", "qte", "qty"]);
        let unit_cost_col = find_col(&["prix unitaire", "cout unitaire"]);
        let total_cost_col = find_col(&["prix total", "cout total"]);

        let mut results = Vec::new();
        let mut matched_links = 0usize;
        let mut total_market_value_eur = 0.0f64;
        let mut matched_cost_basis_eur = 0.0f64;

        for (idx, row) in ws.rows.iter().enumerate() {
            let raw_url = row.first().map(|c| c.formatted.trim()).unwrap_or_default();

            let Some(parsed_link) = parse_card_link(raw_url) else {
                continue;
            };

            let label_cell = row
                .get(1)
                .map(|c| c.formatted.trim())
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(|| parsed_link.product_query.clone());

            let item_key =
                normalize_name(&format!("rendement::{}::{}", parsed_link.url, label_cell));

            let qty = qty_col
                .and_then(|c| row.get(c))
                .and_then(|cell| cell.as_f64())
                .filter(|v| *v > 0.0)
                .unwrap_or(1.0);

            let unit_cost_eur = unit_cost_col
                .and_then(|c| row.get(c))
                .and_then(|cell| cell.as_f64());
            let total_cost_eur = total_cost_col
                .and_then(|c| row.get(c))
                .and_then(|cell| cell.as_f64())
                .or_else(|| unit_cost_eur.map(|u| u * qty));

            // Resolve match priority:
            // 1. User manual link
            // 2. Exact TCGplayer product ID from URL
            // 3. Slug + Set + Game match from Cardmarket URL
            let (match_type, match_confidence, matched_product) =
                if let Some(pid) = manual_links.get(&item_key) {
                    if let Some(prod) = by_id.get(pid) {
                        ("linked".to_string(), 100u8, Some(prod.clone()))
                    } else if let Some(prod) = self.fetch_product_by_id(*pid, usd_to_eur).await? {
                        ("linked".to_string(), 100u8, Some(prod))
                    } else {
                        ("unmatched".to_string(), 0u8, None)
                    }
                } else if let Some(pid) = parsed_link.tcgplayer_product_id {
                    if let Some(prod) = by_id.get(&pid) {
                        ("url_exact".to_string(), 100u8, Some(prod.clone()))
                    } else if let Some(prod) = self.fetch_product_by_id(pid, usd_to_eur).await? {
                        ("url_exact".to_string(), 100u8, Some(prod))
                    } else {
                        ("unmatched".to_string(), 0u8, None)
                    }
                } else if let Some((prod, conf)) = match_from_parsed_link(&parsed_link, &indexed) {
                    ("url_auto".to_string(), conf, Some(prod))
                } else {
                    ("unmatched".to_string(), 0u8, None)
                };

            let unit_tcgcsv_eur = matched_product.as_ref().and_then(|p| p.tcgcsv_price_eur);
            let total_tcgcsv_eur = unit_tcgcsv_eur.map(|u| u * qty);
            let unit_market_eur = matched_product.as_ref().and_then(|p| p.market_price_eur);
            let total_market_eur = unit_market_eur.map(|u| u * qty);
            let unrealized_pnl_eur = match (total_market_eur, total_cost_eur) {
                (Some(mkt), Some(cost)) => Some(mkt - cost),
                _ => None,
            };
            let price_trend = match unrealized_pnl_eur {
                Some(pnl) if pnl > 0.005 => "higher".to_string(),
                Some(pnl) if pnl < -0.005 => "lower".to_string(),
                _ => "neutral".to_string(),
            };

            if let Some(mkt) = total_market_eur {
                matched_links += 1;
                total_market_value_eur += mkt;
                if let Some(cost) = total_cost_eur {
                    matched_cost_basis_eur += cost;
                }
            }

            results.push(RendementLinkRow {
                row_index: idx,
                item_key,
                item_name: label_cell,
                source_url: parsed_link.url,
                platform_label: parsed_link.platform_label,
                quantity: qty,
                unit_cost_eur,
                unit_cost_formatted: unit_cost_eur
                    .map(format_currency_eur)
                    .unwrap_or_else(|| "—".to_string()),
                total_cost_eur,
                total_cost_formatted: total_cost_eur
                    .map(format_currency_eur)
                    .unwrap_or_else(|| "—".to_string()),
                match_type,
                match_confidence,
                matched_product,
                unit_tcgcsv_eur,
                unit_tcgcsv_formatted: unit_tcgcsv_eur
                    .map(format_currency_eur)
                    .unwrap_or_else(|| "—".to_string()),
                unit_market_eur,
                unit_market_formatted: unit_market_eur
                    .map(format_currency_eur)
                    .unwrap_or_else(|| "—".to_string()),
                total_tcgcsv_eur,
                total_tcgcsv_formatted: total_tcgcsv_eur
                    .map(format_currency_eur)
                    .unwrap_or_else(|| "—".to_string()),
                total_market_eur,
                total_market_formatted: total_market_eur
                    .map(format_currency_eur)
                    .unwrap_or_else(|| "—".to_string()),
                unrealized_pnl_eur,
                unrealized_pnl_formatted: unrealized_pnl_eur
                    .map(format_currency_eur)
                    .unwrap_or_else(|| "—".to_string()),
                price_trend,
            });
        }

        let unrealized_pnl_eur = total_market_value_eur - matched_cost_basis_eur;

        Ok(RendementMarketResponse {
            source_sheet: ws.meta.title.clone(),
            usd_to_eur,
            cardmarket_discount_pct: CARDMARKET_DISCOUNT_PCT,
            catalog_products: catalog_count,
            total_links: results.len(),
            matched_links,
            total_market_value_eur,
            total_market_value_formatted: format_currency_eur(total_market_value_eur),
            matched_cost_basis_eur,
            matched_cost_basis_formatted: format_currency_eur(matched_cost_basis_eur),
            unrealized_pnl_eur,
            unrealized_pnl_formatted: format_currency_eur(unrealized_pnl_eur),
            rows: results,
        })
    }
}

/// Parses a Cardmarket, TCGplayer, or generic card URL to extract platform label,
/// game category ID, TCGplayer product ID, and English product/set query slugs.
pub fn parse_card_link(raw_url: &str) -> Option<ParsedCardLink> {
    let trimmed = raw_url.trim();
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return None;
    }

    let parsed = url::Url::parse(trimmed).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    let segments: Vec<&str> = parsed
        .path_segments()
        .map(|s| s.filter(|seg| !seg.is_empty()).collect())
        .unwrap_or_default();

    // 1. Cardmarket URL: /{lang}/{Game}/Products/{Type}/{SetOrSlug}/{CardSlug?}
    if host.contains("cardmarket.com") {
        let products_pos = segments
            .iter()
            .position(|s| s.eq_ignore_ascii_case("products"));
        let game_seg = products_pos
            .and_then(|pos| pos.checked_sub(1))
            .and_then(|idx| segments.get(idx))
            .copied()
            .unwrap_or_default();

        let type_seg = products_pos
            .and_then(|pos| segments.get(pos + 1))
            .copied()
            .unwrap_or_default();

        let (set_hint, raw_slug) = if let Some(pos) = products_pos {
            let after: Vec<&str> = segments.iter().skip(pos + 2).copied().collect();
            match after.as_slice() {
                [set_s, card_s, ..] => (Some(clean_url_slug(set_s)), clean_url_slug(card_s)),
                [only_s] => (None, clean_url_slug(only_s)),
                [] => (None, String::new()),
            }
        } else {
            (None, String::new())
        };

        let is_fusion_world = raw_url.to_ascii_lowercase().contains("fusion-world");
        let category_id = match game_seg.to_ascii_lowercase().as_str() {
            "onepiece" => Some(68),
            "lorcana" => Some(71),
            "dragonballsuper" if is_fusion_world => Some(80),
            "riftbound" => Some(89),
            "pokemon" => Some(3),
            "starwarsunlimited" => Some(79),
            _ => None,
        };

        let mut query = raw_slug.replace("Fusion World", "").trim().to_string();
        if type_seg.eq_ignore_ascii_case("Elite-Trainer-Boxes")
            && !query.to_ascii_lowercase().contains("elite trainer box")
        {
            query.push_str(" Elite Trainer Box");
        }

        return Some(ParsedCardLink {
            url: trimmed.to_string(),
            platform_label: "Cardmarket".to_string(),
            category_id,
            tcgplayer_product_id: None,
            product_query: query,
            set_hint: set_hint.map(|s| s.replace("Fusion World", "").trim().to_string()),
        });
    }

    // 2. TCGplayer URL: /product/{productId}/{slug?}
    if host.contains("tcgplayer.com") {
        let prod_pos = segments
            .iter()
            .position(|s| s.eq_ignore_ascii_case("product"));
        let product_id = prod_pos
            .and_then(|pos| segments.get(pos + 1))
            .and_then(|s| s.parse::<i64>().ok());
        let slug = prod_pos
            .and_then(|pos| segments.get(pos + 2))
            .map(|s| clean_url_slug(s))
            .unwrap_or_default();

        return Some(ParsedCardLink {
            url: trimmed.to_string(),
            platform_label: "TCGplayer".to_string(),
            category_id: None,
            tcgplayer_product_id: product_id,
            product_query: slug,
            set_hint: None,
        });
    }

    // 3. Other websites (eBay, Vinted, etc.)
    let platform_label = if host.contains("ebay.") {
        "eBay".to_string()
    } else if host.contains("vinted.") {
        "Vinted".to_string()
    } else {
        host.trim_start_matches("www.")
            .split('.')
            .next()
            .map(|s| {
                let mut chars = s.chars();
                match chars.next() {
                    Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                    None => "Link".to_string(),
                }
            })
            .unwrap_or_else(|| "Link".to_string())
    };

    let slug = segments
        .last()
        .map(|s| clean_url_slug(s))
        .unwrap_or_default();

    Some(ParsedCardLink {
        url: trimmed.to_string(),
        platform_label,
        category_id: None,
        tcgplayer_product_id: None,
        product_query: slug,
        set_hint: None,
    })
}

fn clean_url_slug(slug: &str) -> String {
    slug.replace(['-', '_'], " ")
        .split_whitespace()
        .filter(|tok| !matches!(tok.to_ascii_lowercase().as_str(), "v1" | "v2" | "v3" | "v4"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn match_from_parsed_link(
    link: &ParsedCardLink,
    indexed: &[(MarketProduct, HashSet<String>, HashSet<String>)],
) -> Option<(MarketProduct, u8)> {
    let query_tokens = token_set(&link.product_query);
    if query_tokens.is_empty() || indexed.is_empty() {
        return None;
    }
    let set_tokens = link.set_hint.as_deref().map(token_set).unwrap_or_default();

    let mut best: Option<(&MarketProduct, f64)> = None;
    for (prod, name_toks, group_toks) in indexed {
        if let Some(cat) = link.category_id {
            if prod.category_id != cat {
                continue;
            }
        }
        if name_toks.is_empty() {
            continue;
        }

        let mut combined_toks = name_toks.clone();
        combined_toks.extend(group_toks.iter().cloned());

        let overlap = query_tokens.intersection(&combined_toks).count();
        if overlap == 0 {
            continue;
        }
        if query_tokens.len() >= 2 && overlap < 2 {
            continue;
        }

        let recall = overlap as f64 / query_tokens.len() as f64;
        let precision = overlap as f64 / name_toks.len().max(1) as f64;
        let mut score = (2.0 * recall * precision.min(1.0)) / (recall + precision.min(1.0));

        // Bonus when the Cardmarket set slug matches the TCGCSV group_name
        if !set_tokens.is_empty() && !group_toks.is_empty() {
            let set_overlap = set_tokens.intersection(group_toks).count();
            if set_overlap > 0 {
                score += 0.12 * (set_overlap as f64 / set_tokens.len() as f64);
            }
        }

        if score >= 0.58 && best.is_none_or(|(_, s)| score > s) {
            best = Some((prod, score));
        }
    }

    best.map(|(prod, score)| (prod.clone(), (score * 100.0).round().min(99.0) as u8))
}

struct HistoriqueColumnMap {
    item_col: Option<usize>,
    cost_col: Option<usize>,
    qty_col: Option<usize>,
    link_col: Option<usize>,
    revente_col: Option<usize>,
    sold_price_col: Option<usize>,
    note_col: Option<usize>,
}

fn detect_historique_columns(ws: &ParsedWorksheet) -> HistoriqueColumnMap {
    let find_col = |keywords: &[&str]| -> Option<usize> {
        ws.columns.iter().find_map(|c| {
            let norm = normalize_name(&c.name);
            if keywords.iter().any(|k| norm.contains(k)) {
                Some(c.index)
            } else {
                None
            }
        })
    };

    let item_col =
        find_col(&["nom", "inventaire", "article", "produit", "carte", "item"]).or_else(|| {
            ws.columns
                .iter()
                .find(|c| c.col_type == ColumnType::Text)
                .map(|c| c.index)
        });
    let cost_col = find_col(&["cout en stock", "prix reel", "prix achat", "cout", "cost"]);
    let qty_col = find_col(&["quantite", "qte", "qty"]);
    let link_col = find_col(&["lien", "cardmarket", "url"]);
    let revente_col = find_col(&["revente"]);
    let sold_price_col = find_col(&["prix de vente", "vente"]);
    let note_col = find_col(&["remarques", "note", "statut", "status", "commentaire"])
        .or_else(|| ws.columns.last().map(|c| c.index));

    HistoriqueColumnMap {
        item_col,
        cost_col,
        qty_col,
        link_col,
        revente_col,
        sold_price_col,
        note_col,
    }
}

fn row_to_market_product(row: &sqlx::sqlite::SqliteRow, usd_to_eur: f64) -> MarketProduct {
    let market_usd: Option<f64> = row.get("market_price_usd");
    let tcgcsv_eur = market_usd.map(|u| (u * usd_to_eur * 100.0).round() / 100.0);
    let adjusted_eur =
        tcgcsv_eur.map(|e| (e * CARDMARKET_ADJUSTMENT_FACTOR * 100.0).round() / 100.0);

    MarketProduct {
        product_id: row.get("product_id"),
        category_id: row.get("category_id"),
        game_name: row.get("game_name"),
        group_id: row.get("group_id"),
        group_name: row.get("group_name"),
        name: row.get("name"),
        image_url: row.get("image_url"),
        product_url: row.get("product_url"),
        sub_type: row.get("sub_type"),
        market_price_usd: market_usd,
        tcgcsv_price_eur: tcgcsv_eur,
        tcgcsv_price_eur_formatted: tcgcsv_eur.map(format_currency_eur),
        market_price_eur: adjusted_eur,
        market_price_eur_formatted: adjusted_eur.map(format_currency_eur),
        updated_at: row.get("updated_at"),
    }
}

pub fn tokenize_search_query(query: &str) -> Vec<String> {
    normalize_name(query)
        .split_whitespace()
        .filter(|t| t.len() >= 2)
        .map(ToString::to_string)
        .take(8)
        .collect()
}

fn token_set(text: &str) -> HashSet<String> {
    let stop: HashSet<&str> = ["the", "and", "of", "en", "fr", "tcg", "card", "game"]
        .into_iter()
        .collect();
    normalize_name(text)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| t.len() >= 2 && !stop.contains(t))
        .map(ToString::to_string)
        .collect()
}

/// Attempts a conservative automatic match between a free-text inventory label and the catalog.
/// Only returns matches above a high confidence threshold so bogus prices are never shown.
fn auto_match_item(
    item_name: &str,
    indexed: &[(MarketProduct, HashSet<String>)],
) -> Option<(MarketProduct, u8)> {
    let query_tokens = token_set(item_name);
    if query_tokens.len() < 2 || indexed.is_empty() {
        return None;
    }

    let norm_item = normalize_name(item_name);
    let hint_cat = detect_game_hint(&norm_item);

    let mut best: Option<(&MarketProduct, f64)> = None;
    for (prod, prod_tokens) in indexed {
        if let Some(cat) = hint_cat {
            if prod.category_id != cat {
                continue;
            }
        }
        if prod_tokens.is_empty() {
            continue;
        }

        let overlap = query_tokens.intersection(prod_tokens).count();
        if overlap < 2 {
            continue;
        }

        let recall = overlap as f64 / query_tokens.len() as f64;
        let precision = overlap as f64 / prod_tokens.len() as f64;
        let f1 = (2.0 * recall * precision) / (recall + precision);

        if f1 >= 0.62 && best.is_none_or(|(_, s)| f1 > s) {
            best = Some((prod, f1));
        }
    }

    best.map(|(prod, score)| (prod.clone(), (score * 100.0).round().min(99.0) as u8))
}

fn detect_game_hint(norm: &str) -> Option<i64> {
    if norm.contains("one piece") || norm.contains("op0") || norm.contains("op1") {
        Some(68)
    } else if norm.contains("lorcana") {
        Some(71)
    } else if norm.contains("dbz")
        || norm.contains("fusion world")
        || norm.contains("dragon ball")
        || norm.contains("fb0")
    {
        Some(80)
    } else if norm.contains("riftbound") {
        Some(89)
    } else {
        None
    }
}
