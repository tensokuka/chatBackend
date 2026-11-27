use revolt_rocket_okapi::revolt_okapi::openapi3::OpenApi;
use rocket::Route;

mod announce;
mod events;
mod proposals;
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
        proposals::vote,
        proposals::add_slot,
        proposals::remove_slot,
        proposals::confirm,
        proposals::reopen,
        proposals::summary,
        rsvp::set,
        rsvp::remove,
        settings::fetch,
        settings::edit,
    ]
}
