#[path = "ui/proxy.rs"]
#[allow(dead_code)]
mod proxy;

mod controllers {
    mod assets;
    mod catalogs;
    mod dashboard;
    mod documents;
    mod embedded;
    mod maintenance;
    mod my_account;
    mod opening_cost;
    mod operations;
    mod pg;
    mod production;
    mod reports;
    mod settings;
    mod settlements;
    mod shell;
    mod startup;
    mod users;
}
