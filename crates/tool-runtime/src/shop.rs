//! Pretend shops for test money. Nothing here reaches a real shop.
use policy_engine::rupees;
use wallet_service::Receipt;

pub const SHOP: &str = "Test Shop";
pub const PIZZA: &str = "Test Pizza Place";
pub const DELIVERY: i64 = 40_00;

pub const ITEMS: [(&str, i64); 3] = [("Test sticker", 49_00), ("Test notebook", 149_00), ("Test headphones", 4_999_00)];
pub const PIZZAS: [(&str, i64); 4] =
    [("Margherita", 199_00), ("Farmhouse", 299_00), ("Paneer Tikka", 349_00), ("Corn and Cheese", 249_00)];

pub fn options(list: &[(&str, i64)]) -> Vec<String> {
    list.iter().map(|(name, price)| format!("{name}, {}", rupees(*price))).collect()
}

/// Takes the order only with a paid receipt for the exact total.
pub fn order_pizza(receipt: &Receipt, total: i64, address: &str) -> Result<String, String> {
    if !receipt.outcome.is_paid() || receipt.merchant != PIZZA || receipt.amount != total {
        return Err("The shop did not get the right payment, so there is no order.".into());
    }
    Ok(format!("TEST Order #{} is placed: {}, to {address}. Status: preparing (pretend).", 1000 + receipt.number, receipt.item))
}
