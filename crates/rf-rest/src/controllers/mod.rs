//! Core REST controllers (wp-includes/rest-api/endpoints) and
//! `create_initial_rest_routes()`.

pub mod application_passwords;
pub mod attachments;
pub mod autosaves;
pub mod block_renderer;
pub mod block_types;
pub mod blocks;
pub mod comments;
pub mod oembed;
pub mod posts;
pub mod posts_query;
pub mod revisions;
pub mod search;
pub mod statuses;
pub mod taxonomies;
pub mod terms;
pub mod types;
pub mod users;

use rf_core::Ctx;
use std::rc::Rc;

/// Run the integrator-provided route registration for a PHP controller class that lives
/// outside rf-rest (see [`crate::bridges::RestBridges::controller_routes`]).
pub fn call_controller_bridge(ctx: &Ctx, class: &str, arg: &str) -> bool {
    let cb = ctx
        .reg::<crate::bridges::RestBridges>()
        .and_then(|b| b.controller_routes.get(class).cloned());
    match cb {
        Some(f) => {
            f(ctx, arg);
            true
        }
        None => false,
    }
}

/// Register the routes of a post type's main controller.
fn register_post_type_controller(ctx: &Ctx, pt: &rf_models::types::PostType) {
    let class = if pt.rest_controller_class.is_empty() {
        "WP_REST_Posts_Controller"
    } else {
        pt.rest_controller_class.as_str()
    };
    let variant = match class {
        "WP_REST_Posts_Controller" => posts::PostsVariant::Posts,
        "WP_REST_Attachments_Controller" => posts::PostsVariant::Attachments,
        "WP_REST_Blocks_Controller" => posts::PostsVariant::Blocks,
        other => {
            if !call_controller_bridge(ctx, other, &pt.name) {
                tracing::debug!(class = other, post_type = %pt.name, "no REST controller bridge registered");
            }
            return;
        }
    };
    Rc::new(posts::PostsController::with_variant(ctx, &pt.name, variant)).register_routes(ctx);
}

/// Controllers of `create_initial_rest_routes()` that are not ported in rf-rest; the
/// integrator registers them through [`crate::bridges::RestBridges::controller_routes`]
/// keyed by PHP class name (they receive an empty string argument).
pub const BRIDGED_CORE_CONTROLLERS: &[&str] = &[
    "WP_REST_Themes_Controller",
    "WP_REST_Plugins_Controller",
    "WP_REST_Sidebars_Controller",
    "WP_REST_Widget_Types_Controller",
    "WP_REST_Widgets_Controller",
    "WP_REST_Block_Directory_Controller",
    "WP_REST_Pattern_Directory_Controller",
    "WP_REST_Block_Patterns_Controller",
    "WP_REST_Block_Pattern_Categories_Controller",
    "WP_REST_Site_Health_Controller",
    "WP_REST_URL_Details_Controller",
    "WP_REST_Menu_Locations_Controller",
    "WP_REST_Edit_Site_Export_Controller",
    "WP_REST_Navigation_Fallback_Controller",
    "WP_REST_Font_Collections_Controller",
    "WP_REST_Abilities_V1_Categories_Controller",
    "WP_REST_Abilities_V1_Run_Controller",
    "WP_REST_Abilities_V1_List_Controller",
    "WP_REST_Icons_Controller",
    "WP_REST_Icon_Collections_Controller",
    "WP_REST_View_Config_Controller",
];

/// Register a taxonomy's REST controller (`$taxonomy->get_rest_controller()`).
fn register_taxonomy_controller(ctx: &Ctx, tax: &rf_models::types::Taxonomy) {
    let class = if tax.rest_controller_class.is_empty() {
        "WP_REST_Terms_Controller"
    } else {
        tax.rest_controller_class.as_str()
    };
    if class == "WP_REST_Terms_Controller" {
        Rc::new(terms::TermsController::new(ctx, &tax.name)).register_routes(ctx);
    } else if !call_controller_bridge(ctx, class, &tax.name) {
        tracing::debug!(class, taxonomy = %tax.name, "no REST controller bridge registered");
    }
}

/// Native class or integrator bridge.
fn bridge_or(ctx: &Ctx, class: &str, native: impl FnOnce()) {
    if !call_controller_bridge(ctx, class, "") {
        native();
    }
}

/// `WP_Navigation_Fallback::update_wp_navigation_post_schema( $schema )`
/// (class-wp-navigation-fallback.php), hooked to `rest_wp_navigation_item_schema`: exposes
/// `status`, `content` (`raw`, `rendered`, `block_version`) and `title.raw` in the `embed`
/// context.
pub fn update_wp_navigation_post_schema(schema: rf_core::Value) -> rf_core::Value {
    let mut schema = schema;
    for path in [
        "/properties/status",
        "/properties/content",
        "/properties/content/properties/raw",
        "/properties/content/properties/rendered",
        "/properties/content/properties/block_version",
        "/properties/title/properties/raw",
    ] {
        if let Some(rf_core::Value::Object(p)) = schema.pointer_mut(path) {
            let mut ctx: Vec<rf_core::Value> =
                crate::util::array_values(p.get("context").unwrap_or(&rf_core::Value::Null));
            ctx.push(rf_core::json!("embed"));
            p.insert("context".into(), rf_core::Value::Array(ctx));
        }
    }
    schema
}

/// `$post_type_object->get_rest_controller()` for the natively ported posts-like classes
/// (`WP_REST_Posts_Controller`, `WP_REST_Attachments_Controller`, `WP_REST_Blocks_Controller`);
/// any other class falls back to a `WP_REST_Posts_Controller`.
pub fn posts_controller_for(ctx: &Ctx, post_type: &str) -> Option<posts::PostsController> {
    let pt = rf_models::post_types::get_post_type_object(ctx, post_type)?;
    let variant = match pt.rest_controller_class.as_str() {
        "WP_REST_Attachments_Controller" => posts::PostsVariant::Attachments,
        "WP_REST_Blocks_Controller" => posts::PostsVariant::Blocks,
        _ => posts::PostsVariant::Posts,
    };
    let name = pt.name.clone();
    Some(posts::PostsController::with_variant(ctx, &name, variant))
}

/// `create_initial_rest_routes()` (rest-api.php), hooked to `rest_api_init` at 99.
///
/// A bridge registered under a natively ported class name (e.g. `WP_REST_Users_Controller`)
/// replaces the native controller.
pub fn create_initial_rest_routes(ctx: &Ctx) {
    let post_types: Vec<rf_models::types::PostType> =
        rf_models::post_types::get_post_types_objects(
            ctx,
            &rf_core::json!({"show_in_rest": true}),
            "and",
        )
        .into_iter()
        .cloned()
        .collect();
    for pt in &post_types {
        if !pt.late_route_registration {
            register_post_type_controller(ctx, pt);
        }
        if rf_models::post_types::post_type_supports(ctx, &pt.name, "revisions") {
            let class = if pt.revisions_rest_controller_class.is_empty() {
                "WP_REST_Revisions_Controller"
            } else {
                pt.revisions_rest_controller_class.as_str()
            };
            if !call_controller_bridge(ctx, class, &pt.name)
                && class == "WP_REST_Revisions_Controller"
            {
                Rc::new(revisions::RevisionsController::new(ctx, &pt.name)).register_routes(ctx);
            }
        }
        if rf_models::post_types::post_type_supports(ctx, &pt.name, "autosave") {
            let class = if pt.autosave_rest_controller_class.is_empty() {
                "WP_REST_Autosaves_Controller"
            } else {
                pt.autosave_rest_controller_class.as_str()
            };
            if !call_controller_bridge(ctx, class, &pt.name)
                && class == "WP_REST_Autosaves_Controller"
            {
                Rc::new(autosaves::AutosavesController::new(ctx, &pt.name)).register_routes(ctx);
            }
        }
        if pt.late_route_registration {
            register_post_type_controller(ctx, pt);
        }
    }
    bridge_or(ctx, "WP_REST_Post_Types_Controller", || {
        Rc::new(types::PostTypesController::default()).register_routes(ctx)
    });
    bridge_or(ctx, "WP_REST_Post_Statuses_Controller", || {
        Rc::new(statuses::PostStatusesController::default()).register_routes(ctx)
    });
    bridge_or(ctx, "WP_REST_Taxonomies_Controller", || {
        Rc::new(taxonomies::TaxonomiesController::default()).register_routes(ctx)
    });
    for tax in rf_models::taxonomies::get_taxonomies_objects(
        ctx,
        &rf_core::json!({"show_in_rest": true}),
        "and",
    ) {
        register_taxonomy_controller(ctx, &tax);
    }
    bridge_or(ctx, "WP_REST_Users_Controller", || {
        Rc::new(users::UsersController::new(ctx)).register_routes(ctx)
    });
    bridge_or(ctx, "WP_REST_Application_Passwords_Controller", || {
        Rc::new(application_passwords::ApplicationPasswordsController::default())
            .register_routes(ctx)
    });
    bridge_or(ctx, "WP_REST_Comments_Controller", || {
        Rc::new(comments::CommentsController::new(ctx)).register_routes(ctx)
    });
    bridge_or(ctx, "WP_REST_Search_Controller", || {
        let handlers = search::wp_rest_search_handlers(ctx);
        Rc::new(search::SearchController::new(handlers)).register_routes(ctx)
    });
    bridge_or(ctx, "WP_REST_Block_Renderer_Controller", || {
        Rc::new(block_renderer::BlockRendererController::default()).register_routes(ctx)
    });
    bridge_or(ctx, "WP_REST_Block_Types_Controller", || {
        Rc::new(block_types::BlockTypesController::default()).register_routes(ctx)
    });
    bridge_or(ctx, "WP_REST_Settings_Controller", || {
        Rc::new(crate::settings::SettingsController::default()).register_routes(ctx)
    });
    for class in BRIDGED_CORE_CONTROLLERS {
        if !call_controller_bridge(ctx, class, "") {
            tracing::trace!(class, "core REST controller not provided by the integrator");
        }
    }
}
