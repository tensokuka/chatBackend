use revolt_rocket_okapi::revolt_okapi::openapi3::OpenApi;
use rocket::Route;

mod events;
mod rsvp;
mod settings;

#[cfg(test)]
mod tests;

pub fn routes() -> (Vec<Route>, OpenApi) {
    openapi_get_routes_spec![
        events::list,
        events::fetch,
        events::create,
        events::edit,
        events::cancel,
        rsvp::set,
        rsvp::remove,
        settings::fetch,
        settings::edit,
    ]
}
