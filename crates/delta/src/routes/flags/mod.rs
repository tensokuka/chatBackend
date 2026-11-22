use revolt_rocket_okapi::revolt_okapi::openapi3::OpenApi;
use rocket::Route;

mod edit;
mod fetch_mine;
mod list;

pub fn routes() -> (Vec<Route>, OpenApi) {
    openapi_get_routes_spec![fetch_mine::fetch, list::list, edit::edit]
}
