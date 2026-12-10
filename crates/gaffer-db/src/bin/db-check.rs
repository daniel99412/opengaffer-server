use std::error::Error;

use gaffer_db::Database;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    dotenvy::dotenv().ok();

    let database = Database::connect_from_env().await?;
    database.migrate().await?;
    database.ping().await?;

    println!("database: ok");
    Ok(())
}
