//! `WP_REST_Attachments_Controller` (class-wp-rest-attachments-controller.php).
//!
//! Reading, updating, deleting and listing attachments are ported here on top of
//! [`PostsController`]. Uploading / editing / sideloading files needs the image and
//! filesystem layers of rf-media and goes through [`crate::bridges::MediaHandler`]
//! (`RestBridges::media`); without one these endpoints return a `rest_upload_unsupported`
//! (501) error.

use super::posts::PostsController;
use crate::api::{rest_authorization_required_code, rest_get_route_for_post};
use crate::controller::{RestController, context_of, rest_error, wp_err};
use crate::request::RestRequest;
use crate::response::RestResponse;
use crate::server::{CREATABLE, EDITABLE, RestEndpoint, RouteArgs, args_from_value};
use crate::util::{array_values, int, to_map, tr};
use indexmap::IndexMap;
use rf_core::hooks::{apply_filters, do_action, has_filter};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, RfResult, Value, WpError, json};
use rf_models::Post;
use rf_models::capabilities::current_user_can;
use std::rc::Rc;

/// Whether the collection route gets a CREATABLE endpoint (always, as in PHP).
pub fn registers_create(_ctx: &Ctx) -> bool {
    true
}

/// `get_media_types()`.
pub fn get_media_types(ctx: &Ctx) -> IndexMap<String, Vec<String>> {
    let mut out: IndexMap<String, Vec<String>> = IndexMap::new();
    for mime in rf_models::posts::counts::get_allowed_mime_types(ctx, None).values() {
        let group = mime.split('/').next().unwrap_or("").to_string();
        out.entry(group).or_default().push(mime.clone());
    }
    out
}

/// `get_item_schema()`.
pub fn item_schema(c: &PostsController, ctx: &Ctx) -> Value {
    let mut schema = c.posts_item_schema(ctx);
    let props = schema["properties"].as_object_mut().expect("properties");
    props.insert("alt_text".into(), json!({"description": tr(ctx, "Alternative text to display when attachment is not displayed."), "type": "string", "context": ["view", "edit", "embed"], "arg_options": {"sanitize_callback": "sanitize_text_field"}}));
    props.insert("caption".into(), json!({"description": tr(ctx, "The attachment caption."), "type": "object", "context": ["view", "edit", "embed"], "arg_options": {"sanitize_callback": null, "validate_callback": null}, "properties": {
        "raw": {"description": tr(ctx, "Caption for the attachment, as it exists in the database."), "type": "string", "context": ["edit"]},
        "rendered": {"description": tr(ctx, "HTML caption for the attachment, transformed for display."), "type": "string", "context": ["view", "edit", "embed"], "readonly": true}
    }}));
    props.insert("description".into(), json!({"description": tr(ctx, "The attachment description."), "type": "object", "context": ["view", "edit"], "arg_options": {"sanitize_callback": null, "validate_callback": null}, "properties": {
        "raw": {"description": tr(ctx, "Description for the attachment, as it exists in the database."), "type": "string", "context": ["edit"]},
        "rendered": {"description": tr(ctx, "HTML description for the attachment, transformed for display."), "type": "string", "context": ["view", "edit"], "readonly": true}
    }}));
    props.insert("media_type".into(), json!({"description": tr(ctx, "Attachment type."), "type": "string", "enum": ["image", "file"], "context": ["view", "edit", "embed"], "readonly": true}));
    props.insert("mime_type".into(), json!({"description": tr(ctx, "The attachment MIME type."), "type": "string", "context": ["view", "edit", "embed"], "readonly": true}));
    props.insert("media_details".into(), json!({"description": tr(ctx, "Details about the media file, specific to its type."), "type": "object", "context": ["view", "edit", "embed"], "readonly": true}));
    props.insert("post".into(), json!({"description": tr(ctx, "The ID for the associated post of the attachment."), "type": "integer", "context": ["view", "edit"]}));
    props.insert("source_url".into(), json!({"description": tr(ctx, "URL to the original attachment file."), "type": "string", "format": "uri", "context": ["view", "edit", "embed"], "readonly": true}));
    props.insert("missing_image_sizes".into(), json!({"description": tr(ctx, "List of the missing image sizes of the attachment."), "type": "array", "items": {"type": "string"}, "context": ["edit"], "readonly": true}));
    props.insert("filename".into(), json!({"description": tr(ctx, "Original attachment file name."), "type": "string", "context": ["view", "edit"], "readonly": true}));
    props.insert("filesize".into(), json!({"description": tr(ctx, "Attachment file size in bytes."), "type": ["integer", "null"], "context": ["view", "edit"], "readonly": true}));
    props.insert("exif_orientation".into(), json!({"description": tr(ctx, "EXIF orientation value. Values 1-8 follow the EXIF specification, where 1 means no rotation needed."), "type": "integer", "context": ["edit"], "readonly": true}));
    let mut sizes = Map::new();
    for name in rf_models::attachments::wp_get_registered_image_subsizes(ctx).keys() {
        sizes.insert(
            name.clone(),
            json!({"type": "integer", "minimum": 1, "maximum": 100}),
        );
    }
    let sizes_v = if sizes.is_empty() {
        json!([])
    } else {
        Value::Object(sizes)
    };
    props.insert("image_quality".into(), json!({"description": tr(ctx, "Encode quality (1-100) from the wp_editor_set_quality filter, resolved against the output MIME type. The \"default\" value applies to the full-size image; \"sizes\" lists per-registered-size overrides where the filtered value differs from \"default\"."), "type": "object", "context": ["edit"], "readonly": true, "properties": {
        "default": {"type": "integer", "minimum": 1, "maximum": 100},
        "sizes": {"type": "object", "properties": sizes_v}
    }}));
    props.insert("image_output_format".into(), json!({"description": tr(ctx, "The output MIME type this image should be converted to, based on the image_editor_output_format filter. Null if no conversion is needed."), "type": ["string", "null"], "context": ["edit"], "readonly": true}));
    props.insert("image_save_progressive".into(), json!({"description": tr(ctx, "Whether to use progressive/interlaced encoding when saving this image."), "type": "boolean", "context": ["edit"], "readonly": true}));
    props.shift_remove("password");
    schema
}

/// `get_collection_params()`.
pub fn collection_params(c: &PostsController, ctx: &Ctx) -> Map<String, Value> {
    let mut params = c.posts_collection_params(ctx);
    if let Some(Value::Object(s)) = params.get_mut("status") {
        s.insert("default".into(), json!("inherit"));
        if let Some(Value::Object(items)) = s.get_mut("items") {
            items.insert("enum".into(), json!(["inherit", "private", "trash"]));
        }
    }
    let media_types: Vec<String> = get_media_types(ctx).keys().cloned().collect();
    params.insert(
        "media_type".into(),
        json!({"default": null, "description": tr(ctx, "Limit result set to attachments of a particular media type or media types."), "type": "array", "items": {"type": "string", "enum": media_types}}),
    );
    params.insert(
        "mime_type".into(),
        json!({"default": null, "description": tr(ctx, "Limit result set to attachments of a particular MIME type or MIME types."), "type": "array", "items": {"type": "string"}}),
    );
    params
}

/// `get_endpoint_args_for_item_schema( CREATABLE )` additions.
pub fn creatable_extra_args(ctx: &Ctx, args: &mut Map<String, Value>) {
    args.insert("generate_sub_sizes".into(), json!({"type": "boolean", "default": true, "description": tr(ctx, "Whether to generate image sub sizes.")}));
    args.insert("convert_format".into(), json!({"type": "boolean", "default": true, "description": tr(ctx, "Whether to convert image formats.")}));
    args.insert(
        "url".into(),
        json!({"type": "string", "format": "uri", "description": tr(ctx, "URL of an external image to sideload into the media library, instead of uploading a file."), "sanitize_callback": "sanitize_url", "validate_callback": "WP_REST_Attachments_Controller::validate_url"}),
    );
}

/// `get_edit_media_item_args()`.
pub fn get_edit_media_item_args(c: &PostsController, ctx: &Ctx) -> Map<String, Value> {
    let t = |s: &str| tr(ctx, s);
    let mut args = to_map(&json!({
        "src": {"description": t("URL to the edited image file."), "type": "string", "format": "uri", "required": true},
        "modifiers": {"description": t("Array of image edits."), "type": "array", "minItems": 1, "items": {
            "description": t("Image edit."), "type": "object", "required": ["type", "args"], "oneOf": [
                {"title": t("Flip"), "properties": {
                    "type": {"description": t("Flip type."), "type": "string", "enum": ["flip"]},
                    "args": {"description": t("Flip arguments."), "type": "object", "required": ["flip"], "properties": {
                        "flip": {"description": t("Flip direction."), "type": "object", "required": ["horizontal", "vertical"], "properties": {
                            "horizontal": {"description": t("Whether to flip in the horizontal direction."), "type": "boolean"},
                            "vertical": {"description": t("Whether to flip in the vertical direction."), "type": "boolean"}
                        }}
                    }}
                }},
                {"title": t("Rotation"), "properties": {
                    "type": {"description": t("Rotation type."), "type": "string", "enum": ["rotate"]},
                    "args": {"description": t("Rotation arguments."), "type": "object", "required": ["angle"], "properties": {
                        "angle": {"description": t("Angle to rotate clockwise in degrees."), "type": "number"}
                    }}
                }},
                {"title": t("Crop"), "properties": {
                    "type": {"description": t("Crop type."), "type": "string", "enum": ["crop"]},
                    "args": {"description": t("Crop arguments."), "type": "object", "required": ["left", "top", "width", "height"], "properties": {
                        "left": {"description": t("Horizontal position from the left to begin the crop as a percentage of the image width."), "type": "number"},
                        "top": {"description": t("Vertical position from the top to begin the crop as a percentage of the image height."), "type": "number"},
                        "width": {"description": t("Width of the crop as a percentage of the image width."), "type": "number"},
                        "height": {"description": t("Height of the crop as a percentage of the image height."), "type": "number"}
                    }}
                }}
            ]
        }},
        "rotation": {"description": t("The amount to rotate the image clockwise in degrees. DEPRECATED: Use `modifiers` instead."), "type": "integer", "minimum": 0, "exclusiveMinimum": true, "maximum": 360, "exclusiveMaximum": true},
        "x": {"description": t("As a percentage of the image, the x position to start the crop from. DEPRECATED: Use `modifiers` instead."), "type": "number", "minimum": 0, "maximum": 100},
        "y": {"description": t("As a percentage of the image, the y position to start the crop from. DEPRECATED: Use `modifiers` instead."), "type": "number", "minimum": 0, "maximum": 100},
        "width": {"description": t("As a percentage of the image, the width to crop the image to. DEPRECATED: Use `modifiers` instead."), "type": "number", "minimum": 0, "maximum": 100},
        "height": {"description": t("As a percentage of the image, the height to crop the image to. DEPRECATED: Use `modifiers` instead."), "type": "number", "minimum": 0, "maximum": 100}
    }));
    let update = c.get_endpoint_args_for_item_schema(ctx, EDITABLE);
    for k in ["caption", "description", "title", "post", "alt_text"] {
        if let Some(v) = update.get(k) {
            args.insert(k.into(), v.clone());
        }
    }
    args
}

fn special_image_sizes() -> [&'static str; 5] {
    [
        "original",
        "scaled",
        "source_original",
        "animated_video",
        "animated_video_poster",
    ]
}

/// `validate_image_size_names( $value, $param )`.
pub fn validate_image_size_names(ctx: &Ctx, value: &Value, param: &str) -> Result<(), WpError> {
    let special = special_image_sizes();
    let mut regular: Vec<String> = rf_models::attachments::wp_get_registered_image_subsizes(ctx)
        .keys()
        .cloned()
        .collect();
    regular.push("full".into());
    regular.retain(|s| !special.contains(&s.as_str()));
    let (items, valid): (Vec<Value>, Vec<String>) = match value {
        Value::String(_) => {
            let mut v = regular.clone();
            v.extend(special.iter().map(|s| s.to_string()));
            (vec![value.clone()], v)
        }
        Value::Array(_) | Value::Object(_) => (array_values(value), regular),
        _ => {
            return Err(WpError::new(
                "rest_invalid_type",
                crate::util::sprintf(
                    &tr(ctx, "%s must be a string or an array of strings."),
                    &[param],
                ),
            ));
        }
    };
    for item in items {
        if !item.as_str().is_some_and(|s| valid.iter().any(|v| v == s)) {
            return Err(WpError::new(
                "rest_not_in_enum",
                crate::util::sprintf(&tr(ctx, "%s contains an invalid image size."), &[param]),
            ));
        }
    }
    Ok(())
}

fn upload_unsupported(ctx: &Ctx) -> WpError {
    WpError::with_data(
        "rest_upload_unsupported",
        tr(
            ctx,
            "Media uploads are not supported by this server configuration.",
        ),
        json!({"status": 501}),
    )
}

/// Registers `/post-process`, `/edit` and (with client side media processing)
/// `/sideload` and `/finalize`.
pub fn register_extra_routes(c: &Rc<PostsController>, ctx: &Ctx) {
    let ns = c.namespace.clone();
    let base = c.rest_base.clone();
    // post-process
    {
        let (c1, c2) = (c.clone(), c.clone());
        let ep = RestEndpoint::new(CREATABLE)
            .callback(move |ctx, r| post_process_item(&c1, ctx, r))
            .permission(move |ctx, r| c2.update_item_permissions_check(ctx, r))
            .args_value(json!({
                "id": {"description": tr(ctx, "Unique identifier for the attachment."), "type": "integer"},
                "action": {"type": "string", "enum": ["create-image-subsizes"], "required": true}
            }));
        crate::api::register_rest_route(
            ctx,
            &ns,
            &format!("/{base}/(?P<id>[\\d]+)/post-process"),
            RouteArgs::new(vec![ep]),
            false,
        );
    }
    // edit
    {
        let (c1, c2) = (c.clone(), c.clone());
        let ep = RestEndpoint::new(CREATABLE)
            .callback(move |ctx, r| edit_media_item(&c1, ctx, r))
            .permission(move |ctx, r| edit_media_item_permissions_check(&c2, ctx, r))
            .args(args_from_value(
                &Value::Object(get_edit_media_item_args(c, ctx)),
                Some(&c.resolver()),
            ));
        crate::api::register_rest_route(
            ctx,
            &ns,
            &format!("/{base}/(?P<id>[\\d]+)/edit"),
            RouteArgs::new(vec![ep]),
            false,
        );
    }
    if crate::bridges::wp_is_client_side_media_processing_enabled(ctx) {
        let schema_cb = {
            let c = c.clone();
            Rc::new(move |ctx: &Ctx| c.get_public_item_schema(ctx)) as crate::server::SchemaCallback
        };
        let (c1, c2) = (c.clone(), c.clone());
        let size_validate: crate::server::ArgCallback = Rc::new(|ctx, v, r, p| {
            if let Err(e) = crate::api::rest_validate_request_arg(ctx, v, r, p) {
                return wp_err(e);
            }
            match validate_image_size_names(ctx, v, p) {
                Ok(()) => Ok(json!(true)),
                Err(e) => wp_err(e),
            }
        });
        let mut args = args_from_value(
            &json!({
                "id": {"description": tr(ctx, "Unique identifier for the attachment."), "type": "integer"},
                "image_size": {
                    "description": tr(ctx, "Image size. Can be a single size name or an array of size names to register the same file under multiple sizes."),
                    "type": ["string", "array"],
                    "items": {"type": "string", "minLength": 1},
                    "minItems": 1,
                    "minLength": 1,
                    "required": true
                },
                "convert_format": {"type": "boolean", "default": true, "description": tr(ctx, "Whether to convert image formats.")}
            }),
            None,
        );
        if let Some(a) = args.get_mut("image_size") {
            *a = a
                .clone()
                .validate_with(move |c, v, r, p| size_validate(c, v, r, p));
        }
        let ep = RestEndpoint::new(CREATABLE)
            .callback(move |ctx, r| sideload_item(&c1, ctx, r))
            .permission(move |ctx, r| edit_media_item_permissions_check(&c2, ctx, r))
            .args(args);
        crate::api::register_rest_route(
            ctx,
            &ns,
            &format!("/{base}/(?P<id>[\\d]+)/sideload"),
            RouteArgs::new(vec![ep])
                .schema_rc(schema_cb.clone())
                .allow_batch(json!(false)),
            false,
        );

        let (c1, c2) = (c.clone(), c.clone());
        let sub_validate: crate::server::ArgCallback = Rc::new(|ctx, v, r, p| {
            if let Err(e) = crate::api::rest_validate_request_arg(ctx, v, r, p) {
                return wp_err(e);
            }
            let list: Vec<(String, Value)> = match v {
                Value::Array(a) => a
                    .iter()
                    .enumerate()
                    .map(|(i, x)| (i.to_string(), x.clone()))
                    .collect(),
                Value::Object(m) => m.iter().map(|(k, x)| (k.clone(), x.clone())).collect(),
                _ => vec![],
            };
            for (idx, sub) in list {
                let size = sub.get("image_size").cloned().unwrap_or(Value::Null);
                if let Err(e) =
                    validate_image_size_names(ctx, &size, &format!("{p}[{idx}][image_size]"))
                {
                    return wp_err(e);
                }
            }
            Ok(json!(true))
        });
        let mut args = args_from_value(
            &json!({
                "id": {"description": tr(ctx, "Unique identifier for the attachment."), "type": "integer"},
                "sub_sizes": {
                    "description": tr(ctx, "Array of sub-size metadata collected from sideload responses."),
                    "type": "array",
                    "default": [],
                    "maxItems": 100,
                    "items": {"type": "object", "properties": {
                        "image_size": {"description": tr(ctx, "Size name, or an array of size names when a single file is registered under multiple sizes with matching dimensions."), "type": ["string", "array"], "items": {"type": "string", "minLength": 1}, "minItems": 1, "minLength": 1, "required": true},
                        "width": {"type": "integer", "minimum": 1},
                        "height": {"type": "integer", "minimum": 1},
                        "file": {"type": "string", "minLength": 1},
                        "mime_type": {"type": "string", "pattern": "^image/.*"},
                        "filesize": {"type": "integer", "minimum": 1},
                        "original_image": {"type": "string", "minLength": 1}
                    }}
                }
            }),
            None,
        );
        if let Some(a) = args.get_mut("sub_sizes") {
            *a = a
                .clone()
                .validate_with(move |c, v, r, p| sub_validate(c, v, r, p));
        }
        let ep = RestEndpoint::new(CREATABLE)
            .callback(move |ctx, r| finalize_item(&c1, ctx, r))
            .permission(move |ctx, r| edit_media_item_permissions_check(&c2, ctx, r))
            .args(args);
        crate::api::register_rest_route(
            ctx,
            &ns,
            &format!("/{base}/(?P<id>[\\d]+)/finalize"),
            RouteArgs::new(vec![ep])
                .schema_rc(schema_cb)
                .allow_batch(json!(false)),
            false,
        );
    }
}

/// `edit_media_item_permissions_check( $request )`.
pub fn edit_media_item_permissions_check(
    c: &PostsController,
    ctx: &Ctx,
    request: &RestRequest,
) -> RfResult<bool> {
    if !current_user_can(ctx, "upload_files", &[]) {
        return rest_error(
            "rest_cannot_edit_image",
            tr(
                ctx,
                "Sorry, you are not allowed to upload media on this site.",
            ),
            rest_authorization_required_code(ctx),
        );
    }
    c.update_item_permissions_check(ctx, request)
}

/// `create_item_permissions_check( $request )`.
pub fn create_item_permissions_check(
    c: &PostsController,
    ctx: &Ctx,
    request: &RestRequest,
) -> RfResult<bool> {
    if !c.create_item_permissions_check(ctx, request)? {
        return Ok(false);
    }
    if !current_user_can(ctx, "upload_files", &[]) {
        return rest_error(
            "rest_cannot_create",
            tr(
                ctx,
                "Sorry, you are not allowed to upload media on this site.",
            ),
            400,
        );
    }
    let post = int(&request.get_param("post"));
    if post != 0 && !current_user_can(ctx, "edit_post", &[json!(post)]) {
        return rest_error(
            "rest_cannot_edit",
            tr(
                ctx,
                "Sorry, you are not allowed to upload media to this post.",
            ),
            rest_authorization_required_code(ctx),
        );
    }
    Ok(true)
}

fn invalid_parent_type(ctx: &Ctx, request: &RestRequest) -> RfResult<Option<WpError>> {
    let post = int(&request.get_param("post"));
    if post > 0 {
        let t = rf_models::posts::get_post_type(ctx, post as u64)?.unwrap_or_default();
        if t == "revision" || t == "attachment" {
            return Ok(Some(WpError::with_data(
                "rest_invalid_param",
                tr(ctx, "Invalid parent type."),
                json!({"status": 400}),
            )));
        }
    }
    Ok(None)
}

/// `create_item( $request )` (file handling through the media bridge).
pub fn create_item(
    c: &PostsController,
    ctx: &Ctx,
    request: &RestRequest,
) -> RfResult<RestResponse> {
    if let Some(e) = invalid_parent_type(ctx, request)? {
        return wp_err(e);
    }
    add_client_side_media_processing_filters(ctx, request);
    let result = if truthy(&request.get_param("url")) {
        create_item_from_url(c, ctx, request)
    } else {
        create_item_from_upload(c, ctx, request)
    };
    remove_client_side_media_processing_filters(ctx);
    result
}

const CLIENT_SIDE_FILTERS: [&str; 5] = [
    "intermediate_image_sizes_advanced",
    "fallback_intermediate_image_sizes",
    "wp_image_maybe_exif_rotate",
    "big_image_size_threshold",
    "image_editor_output_format",
];

/// The `generate_sub_sizes` / `convert_format` handling at the top of `create_item()`.
fn add_client_side_media_processing_filters(ctx: &Ctx, request: &RestRequest) {
    if request.get_param("generate_sub_sizes") == Value::Bool(false) {
        for (tag, v) in [
            ("intermediate_image_sizes_advanced", json!([])),
            ("fallback_intermediate_image_sizes", json!([])),
            ("wp_image_maybe_exif_rotate", json!(false)),
            ("big_image_size_threshold", json!(false)),
        ] {
            let id = if v.is_array() { "__return_empty_array" } else { "__return_false" };
            rf_core::hooks::add_filter(ctx, tag, id, 100, move |_, _, _| v.clone());
        }
    }
    if request.get_param("convert_format") == Value::Bool(false) {
        rf_core::hooks::add_filter(
            ctx,
            "image_editor_output_format",
            "__return_empty_array",
            100,
            |_, _, _| json!([]),
        );
    }
}

/// `remove_client_side_media_processing_filters()`.
fn remove_client_side_media_processing_filters(ctx: &Ctx) {
    for tag in CLIENT_SIDE_FILTERS {
        let id = if matches!(tag, "wp_image_maybe_exif_rotate" | "big_image_size_threshold") {
            "__return_false"
        } else {
            "__return_empty_array"
        };
        rf_core::hooks::remove_filter(ctx, tag, id, Some(100));
    }
}

/// `create_item_from_url( $request )`: the request checks are native; downloading and
/// `media_handle_sideload()` go through [`crate::bridges::MediaHandler::sideload_from_url`].
fn create_item_from_url(
    c: &PostsController,
    ctx: &Ctx,
    request: &RestRequest,
) -> RfResult<RestResponse> {
    if !current_user_can(ctx, "upload_files", &[]) {
        return rest_error(
            "rest_cannot_create",
            tr(ctx, "Sorry, you are not allowed to upload media on this site."),
            rest_authorization_required_code(ctx),
        );
    }
    let url = request.param_str("url");
    let post_id = int(&request.get_param("post")).max(0) as u64;
    // wp_parse_url( $url, PHP_URL_PATH ).
    let path = {
        let no_frag = url.split(['?', '#']).next().unwrap_or("");
        let after_authority = |rest: &str| rest.find('/').map(|i| rest[i..].to_string());
        if let Some(i) = no_frag.find("://") {
            after_authority(&no_frag[i + 3..]).unwrap_or_default()
        } else if let Some(rest) = no_frag.strip_prefix("//") {
            after_authority(rest).unwrap_or_default()
        } else {
            no_frag.to_string()
        }
    };
    let filename = if path.is_empty() {
        String::new()
    } else {
        rf_formatting::url::wp_basename(&path, "")
    };
    if filename.is_empty() {
        return rest_error(
            "rest_invalid_url",
            tr(ctx, "Could not determine a filename from the provided URL."),
            400,
        );
    }
    let mimes = rf_formatting::sanitize::get_allowed_mime_types(ctx);
    let (_, ty) = rf_formatting::sanitize::wp_check_filetype(&filename, &mimes);
    if !ty.as_deref().is_some_and(|t| t.starts_with("image/")) {
        return rest_error(
            "rest_invalid_url",
            tr(ctx, "The provided URL does not point to a supported image file."),
            400,
        );
    }
    let Some(media) = crate::bridges::media(ctx) else {
        return wp_err(upload_unsupported(ctx));
    };
    let id = match media.sideload_from_url(ctx, &url, &filename, post_id)? {
        Ok(id) => id,
        Err(e) => return wp_err(e),
    };
    let attachment = rf_models::posts::get_post(ctx, id)?.unwrap_or_default();
    request.set_param("context", json!("edit"));
    do_action(
        ctx,
        "rest_after_insert_attachment",
        &[
            crate::util::post_hook_value(&attachment),
            request.summary_value(),
            json!(true),
        ],
    );
    let mut response = c.prepare_item_for_response(ctx, &attachment, request)?;
    response.set_status(201);
    response.header(
        "Location",
        json!(rf_core::links::rest_url(ctx, &rest_get_route_for_post(ctx, id))),
        true,
    );
    Ok(response)
}

/// `upload_from_data()` / `upload_from_file()` request checks (before anything is written).
fn check_upload_request(ctx: &Ctx, request: &RestRequest) -> Result<(), WpError> {
    let e = |code: &str, msg: String, status: u16| {
        Err(WpError::with_data(code, msg, json!({"status": status})))
    };
    let files = request.get_file_params();
    let md5 = request
        .get_header_as_array("content_md5")
        .and_then(|v| v.into_iter().next())
        .filter(|v| !v.is_empty() && v != "0");
    let data: Vec<u8> = if let Some(f) = files.first() {
        f.data.clone()
    } else {
        let body = request.get_body();
        if body.is_empty() || body == b"0" {
            return e("rest_upload_no_data", tr(ctx, "No data supplied."), 400);
        }
        let ct = request.get_header_as_array("content_type").unwrap_or_default();
        if ct.is_empty() {
            return e(
                "rest_upload_no_content_type",
                tr(ctx, "No Content-Type supplied."),
                400,
            );
        }
        let cd = request.get_header("content_disposition").unwrap_or_default();
        if cd.is_empty() {
            return e(
                "rest_upload_no_content_disposition",
                tr(ctx, "No Content-Disposition supplied."),
                400,
            );
        }
        if get_filename_from_disposition(&cd).is_none_or(|f| f.is_empty() || f == "0") {
            return e(
                "rest_upload_invalid_disposition",
                tr(ctx, "Invalid Content-Disposition supplied. Content-Disposition needs to be formatted as `attachment; filename=\"image.png\"` or similar."),
                400,
            );
        }
        body
    };
    if let Some(expected) = md5 {
        let actual = hex::encode(<md5::Md5 as md5::Digest>::digest(&data));
        if expected.trim() != actual {
            return e(
                "rest_upload_hash_mismatch",
                tr(ctx, "Content hash did not match expected."),
                412,
            );
        }
    }
    Ok(())
}

/// The uploaded-file / raw-body path of `create_item()`.
fn create_item_from_upload(
    c: &PostsController,
    ctx: &Ctx,
    request: &RestRequest,
) -> RfResult<RestResponse> {
    if let Err(e) = check_upload_request(ctx, request) {
        return wp_err(e);
    }
    let Some(media) = crate::bridges::media(ctx) else {
        return wp_err(upload_unsupported(ctx));
    };
    let files = request.get_file_params();
    let upload = match files.first() {
        Some(f) => crate::bridges::MediaUpload {
            name: f.name.clone(),
            content_type: f.content_type.clone(),
            data: f.data.clone(),
        },
        None => {
            let disposition = request
                .get_header("content_disposition")
                .unwrap_or_default();
            crate::bridges::MediaUpload {
                name: get_filename_from_disposition(&disposition).unwrap_or_default(),
                content_type: request
                    .get_header_as_array("content_type")
                    .and_then(|v| v.into_iter().next())
                    .unwrap_or_default(),
                data: request.get_body(),
            }
        }
    };
    let mut params = Map::new();
    for k in [
        "title",
        "caption",
        "description",
        "alt_text",
        "post",
        "status",
        "author",
        "comment_status",
        "ping_status",
        "slug",
        "generate_sub_sizes",
        "convert_format",
    ] {
        if request.isset(k) {
            params.insert(k.into(), request.get_param(k));
        }
    }
    let id = match media.insert_attachment(ctx, &upload, &params)? {
        Ok(id) => id,
        Err(e) => return wp_err(e),
    };
    let attachment = rf_models::posts::get_post(ctx, id)?.unwrap_or_default();
    do_action(
        ctx,
        "rest_insert_attachment",
        &[
            crate::util::post_hook_value(&attachment),
            request.summary_value(),
            json!(true),
        ],
    );
    let schema = c.get_item_schema(ctx);
    if request.isset("alt_text") {
        let alt = rf_formatting::sanitize::sanitize_text_field(ctx, &request.param_str("alt_text"));
        rf_models::meta::update_post_meta(
            ctx,
            id,
            "_wp_attachment_image_alt",
            json!(alt),
            &json!(""),
        )?;
    }
    if schema
        .pointer("/properties/featured_media")
        .is_some_and(truthy)
        && request.isset("featured_media")
        && let Err(e) = handle_featured_media(c, ctx, &request.get_param("featured_media"), id)?
    {
        return wp_err(e);
    }
    if schema.pointer("/properties/meta").is_some_and(truthy)
        && request.isset("meta")
        && let Err(e) = c.meta.update_value(ctx, &request.get_param("meta"), id)?
    {
        return wp_err(e);
    }
    let attachment = rf_models::posts::get_post(ctx, id)?.unwrap_or_default();
    if let Err(e) = c.update_additional_fields_for_object(
        ctx,
        &crate::util::post_hook_value(&attachment),
        request,
    )? {
        return wp_err(e);
    }
    if let Err(e) = c.handle_terms(ctx, id, request)? {
        return wp_err(e);
    }
    request.set_param("context", json!("edit"));
    do_action(
        ctx,
        "rest_after_insert_attachment",
        &[
            crate::util::post_hook_value(&attachment),
            request.summary_value(),
            json!(true),
        ],
    );
    rf_models::posts::insert::wp_after_insert_post(ctx, id, false, None)?;
    if rf_auth::request::wp_is_serving_rest_request(ctx) {
        ctx.header("X-WP-Upload-Attachment-ID", &id.to_string());
    }
    let mut response = c.prepare_item_for_response(ctx, &attachment, request)?;
    response.set_status(201);
    response.header(
        "Location",
        rf_core::links::rest_url(ctx, &format!("{}/{}/{}", c.namespace, c.rest_base, id)),
        true,
    );
    Ok(response)
}

/// `get_filename_from_disposition( $disposition_header )`.
pub fn get_filename_from_disposition(header: &str) -> Option<String> {
    for value in header.split(',') {
        let value = value.trim();
        if !value.contains(';') {
            continue;
        }
        let (ty, attr_parts) = value.split_once(';').unwrap();
        if ty.trim() != "attachment" && ty.trim() != "inline" && ty.trim() != "form-data" {
            // PHP only checks for `filename=` in the attribute part.
        }
        let attr_parts = attr_parts.trim();
        let Some(rest) = attr_parts.strip_prefix("filename=") else {
            continue;
        };
        let mut filename = rest.trim().to_string();
        if filename.len() >= 2 && filename.starts_with('"') && filename.ends_with('"') {
            filename = filename[1..filename.len() - 1].to_string();
        }
        if !filename.is_empty() {
            return Some(filename);
        }
    }
    None
}

/// `handle_featured_media( $featured_media, $post_id )` (attachment override).
pub fn handle_featured_media(
    c: &PostsController,
    ctx: &Ctx,
    featured: &Value,
    post_id: u64,
) -> RfResult<Result<bool, WpError>> {
    let post_type = rf_models::posts::get_post_type(ctx, post_id)?.unwrap_or_default();
    let mut support = rf_models::posts::insert::current_theme_supports(
        ctx,
        "post-thumbnails",
        &[json!(post_type)],
    ) && rf_models::post_types::post_type_supports(ctx, &post_type, "thumbnail");
    let mime = rf_models::posts::get_post_mime_type(ctx, post_id)?.unwrap_or_default();
    if !support && !mime.is_empty() {
        if rf_models::attachments::wp_attachment_is(ctx, "audio", post_id)? {
            support =
                rf_models::post_types::post_type_supports(ctx, "attachment:audio", "thumbnail")
                    || rf_models::posts::insert::current_theme_supports(
                        ctx,
                        "post-thumbnails",
                        &[json!("attachment:audio")],
                    );
        } else if rf_models::attachments::wp_attachment_is(ctx, "video", post_id)? {
            support =
                rf_models::post_types::post_type_supports(ctx, "attachment:video", "thumbnail")
                    || rf_models::posts::insert::current_theme_supports(
                        ctx,
                        "post-thumbnails",
                        &[json!("attachment:video")],
                    );
        }
    }
    if support {
        return c.handle_featured_media(ctx, featured, post_id);
    }
    Ok(Err(WpError::with_data(
        "rest_no_featured_media",
        crate::util::sprintf(
            &tr(
                ctx,
                "This site does not support post thumbnails on attachments with MIME type %s.",
            ),
            &[&mime],
        ),
        json!({"status": 400}),
    )))
}

/// `update_item( $request )`: the attachment-specific part after `parent::update_item()`.
pub fn after_parent_update(
    c: &PostsController,
    ctx: &Ctx,
    request: &RestRequest,
    before: Option<Post>,
    response: RestResponse,
) -> RfResult<RestResponse> {
    let id = response
        .data
        .get("id")
        .map(crate::util::absint)
        .unwrap_or(0);
    if request.isset("alt_text") {
        rf_models::meta::update_post_meta(
            ctx,
            id,
            "_wp_attachment_image_alt",
            request.get_param("alt_text"),
            &json!(""),
        )?;
    }
    let attachment =
        rf_models::posts::get_post(ctx, crate::util::absint(&request.get_param("id")))?
            .unwrap_or_default();
    if let Err(e) = c.update_additional_fields_for_object(
        ctx,
        &crate::util::post_hook_value(&attachment),
        request,
    )? {
        return wp_err(e);
    }
    request.set_param("context", json!("edit"));
    do_action(
        ctx,
        "rest_after_insert_attachment",
        &[
            crate::util::post_hook_value(&attachment),
            request.summary_value(),
            json!(false),
        ],
    );
    rf_models::posts::insert::wp_after_insert_post(ctx, attachment.id, true, before.as_ref())?;
    c.prepare_item_for_response(ctx, &attachment, request)
}

/// Pre-check of `update_item()`.
pub fn before_update(ctx: &Ctx, request: &RestRequest) -> RfResult<Option<WpError>> {
    invalid_parent_type(ctx, request)
}

/// `post_process_item( $request )`.
pub fn post_process_item(
    c: &PostsController,
    ctx: &Ctx,
    request: &RestRequest,
) -> RfResult<RestResponse> {
    let id = crate::util::absint(&request.get_param("id"));
    if request.param_str("action") == "create-image-subsizes" {
        match crate::bridges::media(ctx) {
            Some(m) => {
                if let Err(e) = m.post_process_item(ctx, id, "create-image-subsizes")? {
                    return wp_err(e);
                }
            }
            None => return wp_err(upload_unsupported(ctx)),
        }
    }
    request.set_param("context", json!("edit"));
    let post = rf_models::posts::get_post(ctx, id)?.unwrap_or_default();
    c.prepare_item_for_response(ctx, &post, request)
}

/// `edit_media_item( $request )`.
pub fn edit_media_item(
    c: &PostsController,
    ctx: &Ctx,
    request: &RestRequest,
) -> RfResult<RestResponse> {
    let Some(media) = crate::bridges::media(ctx) else {
        return wp_err(upload_unsupported(ctx));
    };
    let id = crate::util::absint(&request.get_param("id"));
    let params = request.get_params(ctx);
    let new_id = match media.edit_media_item(ctx, id, &params)? {
        Ok(n) => n,
        Err(e) => return wp_err(e),
    };
    let post = rf_models::posts::get_post(ctx, new_id)?.unwrap_or_default();
    let mut response = c.prepare_item_for_response(ctx, &post, request)?;
    response.set_status(201);
    response.header(
        "Location",
        rf_core::links::rest_url(ctx, &format!("{}/{}/{}", c.namespace, c.rest_base, new_id)),
        true,
    );
    Ok(response)
}

/// `sideload_item( $request )`.
pub fn sideload_item(
    c: &PostsController,
    ctx: &Ctx,
    request: &RestRequest,
) -> RfResult<RestResponse> {
    let Some(media) = crate::bridges::media(ctx) else {
        return wp_err(upload_unsupported(ctx));
    };
    let id = crate::util::absint(&request.get_param("id"));
    let files = request.get_file_params();
    let upload = match files.first() {
        Some(f) => crate::bridges::MediaUpload {
            name: f.name.clone(),
            content_type: f.content_type.clone(),
            data: f.data.clone(),
        },
        None => crate::bridges::MediaUpload {
            name: get_filename_from_disposition(
                &request
                    .get_header("content_disposition")
                    .unwrap_or_default(),
            )
            .unwrap_or_default(),
            content_type: request.get_header("content_type").unwrap_or_default(),
            data: request.get_body(),
        },
    };
    let size = to_php_string(&request.get_param("image_size"));
    if let Err(e) = media.sideload_item(ctx, id, &upload, &size)? {
        return wp_err(e);
    }
    request.set_param("context", json!("edit"));
    let post = rf_models::posts::get_post(ctx, id)?.unwrap_or_default();
    c.prepare_item_for_response(ctx, &post, request)
}

/// `finalize_item( $request )`.
pub fn finalize_item(
    c: &PostsController,
    ctx: &Ctx,
    request: &RestRequest,
) -> RfResult<RestResponse> {
    let Some(media) = crate::bridges::media(ctx) else {
        return wp_err(upload_unsupported(ctx));
    };
    let id = crate::util::absint(&request.get_param("id"));
    if let Err(e) = media.post_process_item(ctx, id, "finalize")? {
        return wp_err(e);
    }
    request.set_param("context", json!("edit"));
    let post = rf_models::posts::get_post(ctx, id)?.unwrap_or_default();
    c.prepare_item_for_response(ctx, &post, request)
}

/// Query args added by `get_items()` before `prepare_items_query()` (none).
pub fn extend_query_args(
    _c: &PostsController,
    _ctx: &Ctx,
    args: Map<String, Value>,
    _request: &RestRequest,
) -> Map<String, Value> {
    args
}

/// `prepare_items_query( $prepared_args, $request )`.
pub fn prepare_items_query(
    _c: &PostsController,
    ctx: &Ctx,
    mut q: Map<String, Value>,
    request: &RestRequest,
) -> Map<String, Value> {
    if !q.get("post_status").is_some_and(truthy) {
        q.insert("post_status".into(), json!("inherit"));
    }
    let media_types = get_media_types(ctx);
    let mut all: Vec<String> = Vec::new();
    let mt = request.get_param("media_type");
    if truthy(&mt) && crate::util::is_array(&mt) {
        for t in array_values(&mt) {
            if let Some(list) = media_types.get(&to_php_string(&t)) {
                all.extend(list.iter().cloned());
            }
        }
    }
    let mime = request.get_param("mime_type");
    if truthy(&mime) && crate::util::is_array(&mime) {
        for m in array_values(&mime) {
            let m = to_php_string(&m);
            let group = m.split('/').next().unwrap_or("");
            if media_types.get(group).is_some_and(|l| l.contains(&m)) {
                all.push(m);
            }
        }
    }
    if !all.is_empty() {
        let mut u: Vec<String> = Vec::new();
        for m in all {
            if !u.contains(&m) {
                u.push(m);
            }
        }
        q.insert("post_mime_type".into(), json!(u));
    }
    q
}

/// `prepare_item_for_database( $request )` (attachment additions).
pub fn prepare_item_for_database(
    _c: &PostsController,
    _ctx: &Ctx,
    mut p: Map<String, Value>,
    request: &RestRequest,
) -> Map<String, Value> {
    for (param, col) in [("caption", "post_excerpt"), ("description", "post_content")] {
        if request.isset(param) {
            let v = request.get_param(param);
            if let Value::String(s) = &v {
                p.insert(col.into(), json!(s));
            } else if let Some(raw) = v.get("raw").filter(|x| !x.is_null()) {
                p.insert(col.into(), raw.clone());
            }
        }
    }
    if request.isset("post") {
        p.insert("post_parent".into(), json!(int(&request.get_param("post"))));
    }
    p
}

/// `prepare_item_for_response( $item, $request )`.
pub fn prepare_item_for_response(
    c: &PostsController,
    ctx: &Ctx,
    post: &Post,
    request: &RestRequest,
    fields: &[String],
) -> RfResult<RestResponse> {
    // parent::prepare_item_for_response()
    let mut data = Map::new();
    c.prepare_common_fields(ctx, post, request, fields, &mut data)?;
    let parent = c.finish_response(ctx, post, request, fields, data)?;
    let mut data = match parent.data.clone() {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    let has = |f: &str| fields.iter().any(|x| x == f);
    if has("description") {
        let rendered =
            rf_core::hooks::apply_filters_str(ctx, "the_content", post.post_content.clone(), &[]);
        data.insert(
            "description".into(),
            json!({"raw": post.post_content, "rendered": rendered}),
        );
    }
    if has("caption") {
        let caption = apply_filters(
            ctx,
            "get_the_excerpt",
            json!(post.post_excerpt),
            &[crate::util::post_hook_value(post)],
        );
        let caption = apply_filters(ctx, "the_excerpt", caption, &[]);
        data.insert(
            "caption".into(),
            json!({"raw": post.post_excerpt, "rendered": caption}),
        );
    }
    if has("alt_text") {
        data.insert(
            "alt_text".into(),
            rf_models::meta::get_post_meta(ctx, post.id, "_wp_attachment_image_alt", true)?,
        );
    }
    let is_image = rf_models::attachments::wp_attachment_is_image(ctx, post.id)?;
    if has("media_type") {
        data.insert(
            "media_type".into(),
            json!(if is_image { "image" } else { "file" }),
        );
    }
    if has("mime_type") {
        data.insert("mime_type".into(), json!(post.post_mime_type));
    }
    if has("media_details") {
        data.insert("media_details".into(), media_details(ctx, post)?);
    }
    if has("post") {
        data.insert(
            "post".into(),
            if post.post_parent != 0 {
                json!(post.post_parent)
            } else {
                Value::Null
            },
        );
    }
    if has("source_url") {
        data.insert(
            "source_url".into(),
            rf_models::attachments::wp_get_attachment_url(ctx, post.id)?
                .map(Value::String)
                .unwrap_or(json!(false)),
        );
    }
    if has("missing_image_sizes") {
        data.insert(
            "missing_image_sizes".into(),
            json!(missing_image_sizes(ctx, post)?),
        );
    }
    if has("filename") {
        data.insert(
            "filename".into(),
            get_attachment_filename(ctx, post.id)?
                .map(Value::String)
                .unwrap_or(Value::Null),
        );
    }
    if has("filesize") {
        data.insert(
            "filesize".into(),
            get_attachment_filesize(ctx, post.id)?
                .map(|n| json!(n))
                .unwrap_or(Value::Null),
        );
    }
    let meta = rf_models::attachments::wp_get_attachment_metadata(ctx, post.id, true)?;
    if has("exif_orientation") && is_image {
        let o = meta
            .as_ref()
            .and_then(|m| m.get("image_meta"))
            .and_then(|im| im.get("orientation"))
            .map(int)
            .filter(|o| *o > 0)
            .unwrap_or(1);
        data.insert("exif_orientation".into(), json!(o));
    }
    if is_image {
        let mime = post.post_mime_type.clone();
        let output_mime = || {
            let file = rf_models::attachments::get_attached_file(ctx, post.id, false)
                .ok()
                .flatten()
                .unwrap_or_default();
            let mut m = Map::new();
            m.insert(mime.clone(), json!(mime));
            let f = apply_filters(
                ctx,
                "image_editor_output_format",
                Value::Object(m),
                &[json!(file), json!(mime)],
            );
            f.get(&mime)
                .map(to_php_string)
                .unwrap_or_else(|| mime.clone())
        };
        if has("image_output_format") {
            let out = output_mime();
            data.insert(
                "image_output_format".into(),
                if out != mime { json!(out) } else { Value::Null },
            );
        }
        if has("image_save_progressive") {
            data.insert(
                "image_save_progressive".into(),
                json!(truthy(&apply_filters(
                    ctx,
                    "image_save_progressive",
                    json!(false),
                    &[json!(mime)]
                ))),
            );
        }
        if has("image_quality") {
            let out = output_mime();
            let w = meta
                .as_ref()
                .and_then(|m| m.get("width"))
                .map(int)
                .unwrap_or(0)
                .max(0);
            let h = meta
                .as_ref()
                .and_then(|m| m.get("height"))
                .map(int)
                .unwrap_or(0)
                .max(0);
            let full = wp_get_image_encode_quality(ctx, &out, w, h);
            let mut sizes = Map::new();
            for (name, sd) in rf_models::attachments::wp_get_registered_image_subsizes(ctx) {
                let q = wp_get_image_encode_quality(
                    ctx,
                    &out,
                    sd.get("width").map(int).unwrap_or(0),
                    sd.get("height").map(int).unwrap_or(0),
                );
                if q != full {
                    sizes.insert(name, json!(q));
                }
            }
            data.insert("image_quality".into(), json!({"default": full, "sizes": if sizes.is_empty() { json!([]) } else { Value::Object(sizes) }}));
        }
    }
    let context = context_of(request);
    let data = c.filter_response_by_context(ctx, Value::Object(data), &context);
    let mut response = RestResponse::new(data);
    for (rel, links) in parent.get_links() {
        for l in links {
            response.add_link(rel, &l.href, l.attributes.clone());
        }
    }
    if has_filter(ctx, "rest_prepare_attachment") {
        let v = apply_filters(
            ctx,
            "rest_prepare_attachment",
            response.to_value(),
            &[crate::util::post_hook_value(post), request.summary_value()],
        );
        response.update_from_value(v);
    }
    Ok(response)
}

/// `wp_get_image_encode_quality( $mime_type, $size )` (media.php) — the
/// `wp_editor_set_quality` filter over the mime default (82 for JPEG/WebP/AVIF..., 86 for
/// WebP, 90 for PNG...).
pub fn wp_get_image_encode_quality(ctx: &Ctx, mime: &str, w: i64, h: i64) -> i64 {
    let default = match mime {
        "image/webp" => 86,
        "image/avif" => 52,
        _ => 82,
    };
    let q = apply_filters(
        ctx,
        "wp_editor_set_quality",
        json!(default),
        &[json!(mime), json!({"width": w, "height": h})],
    );
    let q = int(&q);
    if (1..=100).contains(&q) { q } else { default }
}

/// The `media_details` member.
fn media_details(ctx: &Ctx, post: &Post) -> RfResult<Value> {
    if let Some(m) = crate::bridges::media(ctx) {
        return Ok(m.media_details(ctx, post.id));
    }
    default_media_details(ctx, post)
}

/// The `media_details` member built from `wp_get_attachment_metadata()` (what
/// `prepare_item_for_response()` does; media handlers can delegate to it).
pub fn default_media_details(ctx: &Ctx, post: &Post) -> RfResult<Value> {
    let meta = rf_models::attachments::wp_get_attachment_metadata(ctx, post.id, false)?;
    let Some(mut meta) = meta.filter(|m| !m.is_empty()) else {
        return Ok(json!({}));
    };
    let sizes = meta.get("sizes").cloned().unwrap_or(Value::Null);
    if truthy(&sizes) {
        let mut out = Map::new();
        for (size, sd) in to_map(&sizes) {
            let mut sd = to_map(&sd);
            if let Some(mt) = sd.shift_remove("mime-type") {
                sd.insert("mime_type".into(), mt);
            }
            if let Some(src) = rf_models::attachments::wp_get_attachment_image_src(
                ctx,
                post.id,
                &rf_models::attachments::ImageSize::Named(size.clone()),
            )? {
                sd.insert("source_url".into(), json!(src.0));
            }
            out.insert(size, Value::Object(sd));
        }
        if let Some(full) = rf_models::attachments::wp_get_attachment_image_src(
            ctx,
            post.id,
            &rf_models::attachments::ImageSize::Named("full".into()),
        )? {
            let file = full.0.rsplit('/').next().unwrap_or("").to_string();
            out.insert(
                "full".into(),
                json!({"file": file, "width": full.1, "height": full.2, "mime_type": post.post_mime_type, "source_url": full.0}),
            );
        }
        meta.insert("sizes".into(), Value::Object(out));
    } else {
        meta.insert("sizes".into(), json!({}));
    }
    Ok(Value::Object(meta))
}

fn missing_image_sizes(ctx: &Ctx, post: &Post) -> RfResult<Vec<String>> {
    // wp_get_missing_image_subsizes(): registered sizes not in the metadata whose
    // dimensions are smaller than the original (only for images with metadata).
    if !rf_models::attachments::wp_attachment_is_image(ctx, post.id)? {
        if post.post_mime_type == "application/pdf" {
            let meta = rf_models::attachments::wp_get_attachment_metadata(ctx, post.id, true)?
                .unwrap_or_default();
            let have: Vec<String> = meta
                .get("sizes")
                .map(to_map)
                .unwrap_or_default()
                .keys()
                .cloned()
                .collect();
            let mut fallback = json!(["thumbnail", "medium", "large"]);
            fallback = apply_filters(
                ctx,
                "fallback_intermediate_image_sizes",
                fallback,
                &[Value::Object(meta.clone())],
            );
            let fb: Vec<String> = array_values(&fallback).iter().map(to_php_string).collect();
            return Ok(
                rf_models::attachments::wp_get_registered_image_subsizes(ctx)
                    .keys()
                    .filter(|k| fb.contains(k) && !have.contains(k))
                    .cloned()
                    .collect(),
            );
        }
        return Ok(vec![]);
    }
    let registered = rf_models::attachments::wp_get_registered_image_subsizes(ctx);
    let meta = rf_models::attachments::wp_get_attachment_metadata(ctx, post.id, false)?
        .unwrap_or_default();
    // Meta error?
    if meta.is_empty() {
        return Ok(registered.keys().cloned().collect());
    }
    // TODO(rf-media): with `original_image`, PHP reads the original file's dimensions
    // (`wp_getimagesize( wp_get_original_image_path() )`).
    let (w, h) = (
        meta.get("width").map(int).unwrap_or(0),
        meta.get("height").map(int).unwrap_or(0),
    );
    let have = meta.get("sizes").map(to_map).unwrap_or_default();
    let mut missing = Map::new();
    for (name, sd) in registered {
        let sw = sd.get("width").map(int).unwrap_or(0);
        let sh = sd.get("height").map(int).unwrap_or(0);
        let crop = sd.get("crop").cloned().unwrap_or(Value::Bool(false));
        if image_resize_dimensions(ctx, w, h, sw, sh, &crop) && !have.contains_key(&name) {
            missing.insert(name, sd);
        }
    }
    let v = apply_filters(
        ctx,
        "wp_get_missing_image_subsizes",
        Value::Object(missing),
        &[Value::Object(meta), json!(post.id)],
    );
    // array_keys(): a list yields its indexes.
    Ok(match v {
        Value::Object(m) => m.keys().cloned().collect(),
        Value::Array(a) => (0..a.len()).map(|i| i.to_string()).collect(),
        _ => vec![],
    })
}

/// `image_resize_dimensions( ... )` (media.php) reduced to "would a sub-size be made":
/// `false` when the image is too small, the target has no dimensions, or the result
/// would be (fuzzily) identical to the original (`wp_image_resize_identical_dimensions`).
fn image_resize_dimensions(
    ctx: &Ctx,
    orig_w: i64,
    orig_h: i64,
    dest_w: i64,
    dest_h: i64,
    crop: &Value,
) -> bool {
    if orig_w <= 0 || orig_h <= 0 || (dest_w <= 0 && dest_h <= 0) {
        return false;
    }
    let pre = apply_filters(
        ctx,
        "image_resize_dimensions",
        Value::Null,
        &[json!(orig_w), json!(orig_h), json!(dest_w), json!(dest_h), crop.clone()],
    );
    if !pre.is_null() {
        return truthy(&pre);
    }
    let (new_w, new_h) = if truthy(crop) {
        let aspect = orig_w as f64 / orig_h as f64;
        let mut nw = dest_w.min(orig_w);
        let mut nh = dest_h.min(orig_h);
        if nw == 0 {
            nw = (nh as f64 * aspect).round() as i64;
        }
        if nh == 0 {
            nh = (nw as f64 / aspect).round() as i64;
        }
        (nw, nh)
    } else {
        rf_models::attachments::wp_constrain_dimensions(ctx, orig_w, orig_h, dest_w, dest_h)
    };
    if (new_w - orig_w).abs() <= 1 && (new_h - orig_h).abs() <= 1 {
        let proceed = apply_filters(
            ctx,
            "wp_image_resize_identical_dimensions",
            json!(false),
            &[json!(orig_w), json!(orig_h)],
        );
        if !truthy(&proceed) {
            return false;
        }
    }
    true
}

fn basename(p: &str) -> String {
    p.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_string()
}

/// `wp_get_original_image_path( $attachment_id )`.
fn original_image_path(ctx: &Ctx, id: u64) -> RfResult<Option<String>> {
    if !rf_models::attachments::wp_attachment_is_image(ctx, id)? {
        return Ok(None);
    }
    let meta = rf_models::attachments::wp_get_attachment_metadata(ctx, id, false)?;
    let file = rf_models::attachments::get_attached_file(ctx, id, true)?;
    let path = match (
        meta.as_ref()
            .and_then(|m| m.get("original_image"))
            .map(to_php_string)
            .filter(|s| !s.is_empty()),
        file,
    ) {
        (Some(orig), Some(f)) => Some(format!(
            "{}/{}",
            rf_models::attachments::php_dirname(&f),
            basename(&orig)
        )),
        (_, f) => f,
    };
    let v = apply_filters(
        ctx,
        "wp_get_original_image_path",
        path.clone().map(Value::String).unwrap_or(json!(false)),
        &[json!(id)],
    );
    Ok(if truthy(&v) {
        Some(to_php_string(&v))
    } else {
        None
    })
}

fn get_attachment_filename(ctx: &Ctx, id: u64) -> RfResult<Option<String>> {
    if let Some(p) = original_image_path(ctx, id)? {
        return Ok(Some(basename(&p)));
    }
    Ok(rf_models::attachments::get_attached_file(ctx, id, false)?.map(|p| basename(&p)))
}

fn get_attachment_filesize(ctx: &Ctx, id: u64) -> RfResult<Option<i64>> {
    let meta = rf_models::attachments::wp_get_attachment_metadata(ctx, id, false)?;
    if let Some(fs) = meta
        .as_ref()
        .and_then(|m| m.get("filesize"))
        .filter(|v| crate::util::is_numeric(v))
        .map(int)
        && fs > 0
    {
        return Ok(Some(fs));
    }
    let path = match original_image_path(ctx, id)? {
        Some(p) => Some(p),
        None => rf_models::attachments::get_attached_file(ctx, id, false)?,
    };
    if let Some(p) = path
        && let Ok(md) = std::fs::metadata(&p)
    {
        let size = md.len() as i64;
        return Ok(Some(int(&apply_filters(
            ctx,
            "wp_filesize",
            json!(size),
            &[json!(p)],
        ))));
    }
    Ok(None)
}

/// `prepare_links( $post )` additions (`attached-to`).
pub fn extra_links(ctx: &Ctx, post: &Post, links: &mut Map<String, Value>) -> RfResult<()> {
    if post.post_parent != 0
        && let Some(parent) = rf_models::posts::get_post(ctx, post.post_parent)?
    {
        links.insert(
            "https://api.w.org/attached-to".into(),
            json!({"href": rf_core::links::rest_url(ctx, &rest_get_route_for_post(ctx, parent.id)), "embeddable": true, "post_type": parent.post_type, "id": parent.id}),
        );
    }
    Ok(())
}

/// `rest_validate_request_arg` + `wp_http_validate_url()` for the `url` arg.
pub fn validate_url(ctx: &Ctx, url: &Value, request: &RestRequest, param: &str) -> RfResult<Value> {
    if let Err(e) = crate::api::rest_validate_request_arg(ctx, url, request, param) {
        return wp_err(e);
    }
    let u = to_php_string(url);
    let ok = (u.starts_with("http://") || u.starts_with("https://"))
        && !u.contains("localhost")
        && !u.contains("127.0.0.1");
    if !ok {
        return rest_error(
            "rest_invalid_url",
            tr(
                ctx,
                "Invalid URL. Provide a valid, publicly reachable HTTP or HTTPS image URL.",
            ),
            400,
        );
    }
    Ok(json!(true))
}
