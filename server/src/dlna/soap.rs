//! The XML of UPnP: the device and service descriptions, SOAP messages and DIDL-Lite listings.

use super::directory::Entry;

pub const DIRECTORY: &str = "urn:schemas-upnp-org:service:ContentDirectory:1";
pub const CONNECTIONS: &str = "urn:schemas-upnp-org:service:ConnectionManager:1";
pub const SERVER: &str = "urn:schemas-upnp-org:device:MediaServer:1";

pub fn escape(text: &str) -> String {
    let allowed: String = text.chars().filter(|&c| matches!(c, '\t' | '\n' | '\r') || (c >= ' ' && !matches!(c, '\u{fffe}' | '\u{ffff}'))).collect();
    quick_xml::escape::escape(&allowed).into_owned()
}

/// The text of one argument of a SOAP request.
pub fn argument(body: &str, name: &str) -> Option<String> {
    let open = format!("<{name}");
    let mut from = 0;
    loop {
        let at = from + body[from..].find(&open)? + open.len();
        let rest = &body[at..];
        if rest.starts_with("/>") {
            return Some(String::new());
        }
        if rest.starts_with(['>', ' ']) {
            let start = rest.find('>')? + 1;
            if rest[..start].ends_with("/>") {
                return Some(String::new());
            }
            let end = rest[start..].find(&format!("</{name}>"))? + start;
            return quick_xml::escape::unescape(&rest[start..end]).ok().map(|v| v.into_owned());
        }
        from = at;
    }
}

fn envelope(body: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
         s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body>{body}</s:Body></s:Envelope>"
    )
}

pub fn response(service: &str, action: &str, values: &[(&str, String)]) -> String {
    let inner: String = values.iter().map(|(k, v)| format!("<{k}>{}</{k}>", escape(v))).collect();
    envelope(&format!("<u:{action}Response xmlns:u=\"{service}\">{inner}</u:{action}Response>"))
}

pub fn fault(code: u16) -> String {
    let what = match code {
        401 => "Invalid Action",
        402 => "Invalid Args",
        701 => "No such object",
        708 => "Unsupported or invalid search criteria",
        _ => "Action Failed",
    };
    envelope(&format!(
        "<s:Fault><faultcode>s:Client</faultcode><faultstring>UPnPError</faultstring><detail><UPnPError \
         xmlns=\"urn:schemas-upnp-org:control-1-0\"><errorCode>{code}</errorCode><errorDescription>{what}</errorDescription></UPnPError></detail></s:Fault>"
    ))
}

/// One `res` of a listed file.
pub struct Resource {
    pub url: String,
    pub protocol: String,
    pub attributes: Vec<(&'static str, String)>,
}

pub fn didl(entries: &[(Entry, Vec<Resource>, Option<String>)]) -> String {
    let mut out = String::from(
        "<DIDL-Lite xmlns=\"urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
         xmlns:upnp=\"urn:schemas-upnp-org:metadata-1-0/upnp/\" xmlns:dlna=\"urn:schemas-dlna-org:metadata-1-0/\">",
    );
    for (e, resources, picture) in entries {
        let tag = if e.children.is_some() { "container" } else { "item" };
        out.push_str(&format!("<{tag} id=\"{}\" parentID=\"{}\" restricted=\"1\"", e.object.id(), escape(&e.parent)));
        if let Some(n) = e.children {
            out.push_str(&format!(" searchable=\"1\" childCount=\"{n}\""));
        }
        out.push_str(&format!("><dc:title>{}</dc:title><upnp:class>{}</upnp:class>", escape(&e.title), e.class));
        let mut add = |name: &str, value: &str| {
            if !value.is_empty() {
                out.push_str(&format!("<{name}>{}</{name}>", escape(value)));
            }
        };
        add("dc:date", e.date.as_deref().unwrap_or(""));
        add("upnp:artist", &e.artist);
        add("dc:creator", &e.artist);
        add("upnp:album", &e.album);
        add("upnp:originalTrackNumber", &e.track.map_or_else(String::new, |t| t.to_string()));
        if let Some(url) = picture {
            out.push_str(&format!("<upnp:albumArtURI dlna:profileID=\"JPEG_TN\">{}</upnp:albumArtURI>", escape(url)));
        }
        for r in resources {
            out.push_str(&format!("<res protocolInfo=\"{}\"", escape(&r.protocol)));
            for (name, value) in &r.attributes {
                out.push_str(&format!(" {name}=\"{}\"", escape(value)));
            }
            out.push_str(&format!(">{}</res>", escape(&r.url)));
        }
        out.push_str(&format!("</{tag}>"));
    }
    out.push_str("</DIDL-Lite>");
    out
}

pub struct Icon {
    pub kind: &'static str,
    pub size: u32,
}

pub fn description(name: &str, udn: &str, version: &str, web: Option<&str>, icons: &[Icon]) -> String {
    let icons: String = icons
        .iter()
        .map(|i| {
            format!(
                "<icon><mimetype>image/{}</mimetype><width>{size}</width><height>{size}</height><depth>24</depth><url>/icon/{size}.{}</url></icon>",
                i.kind,
                if i.kind == "jpeg" { "jpg" } else { "png" },
                size = i.size
            )
        })
        .collect();
    let service = |kind: &str, name: &str| {
        format!(
            "<service><serviceType>{kind}</serviceType><serviceId>urn:upnp-org:serviceId:{name}</serviceId><SCPDURL>/{name}.xml</SCPDURL>\
             <controlURL>/{name}/control</controlURL><eventSubURL>/{name}/event</eventSubURL></service>"
        )
    };
    let web = web.map_or_else(String::new, |w| format!("<presentationURL>{}</presentationURL>", escape(w)));
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<root xmlns=\"urn:schemas-upnp-org:device-1-0\" xmlns:dlna=\"urn:schemas-dlna-org:device-1-0\">\
         <specVersion><major>1</major><minor>0</minor></specVersion><device><deviceType>{SERVER}</deviceType><friendlyName>{}</friendlyName>\
         <manufacturer>SymPlex</manufacturer><modelDescription>SymPlex media server</modelDescription><modelName>SymPlex</modelName>\
         <modelNumber>{version}</modelNumber><UDN>{udn}</UDN><dlna:X_DLNADOC>DMS-1.50</dlna:X_DLNADOC><iconList>{icons}</iconList>\
         <serviceList>{}{}</serviceList>{web}</device></root>",
        escape(name),
        service(DIRECTORY, "ContentDirectory"),
        service(CONNECTIONS, "ConnectionManager"),
    )
}

/// An action with its arguments: the name, whether it goes in, and the state variable that types it.
type Action = (&'static str, &'static [(&'static str, bool, &'static str)]);
/// A state variable: name, data type and whether changes are sent to subscribers.
type Variable = (&'static str, &'static str, bool);

const LISTING: [(&str, bool, &str); 4] = [
    ("Result", false, "A_ARG_TYPE_Result"),
    ("NumberReturned", false, "A_ARG_TYPE_Count"),
    ("TotalMatches", false, "A_ARG_TYPE_Count"),
    ("UpdateID", false, "A_ARG_TYPE_UpdateID"),
];

const DIRECTORY_ACTIONS: &[Action] = &[
    ("GetSearchCapabilities", &[("SearchCaps", false, "SearchCapabilities")]),
    ("GetSortCapabilities", &[("SortCaps", false, "SortCapabilities")]),
    ("GetSystemUpdateID", &[("Id", false, "SystemUpdateID")]),
    (
        "Browse",
        &[
            ("ObjectID", true, "A_ARG_TYPE_ObjectID"),
            ("BrowseFlag", true, "A_ARG_TYPE_BrowseFlag"),
            ("Filter", true, "A_ARG_TYPE_Filter"),
            ("StartingIndex", true, "A_ARG_TYPE_Index"),
            ("RequestedCount", true, "A_ARG_TYPE_Count"),
            ("SortCriteria", true, "A_ARG_TYPE_SortCriteria"),
            LISTING[0],
            LISTING[1],
            LISTING[2],
            LISTING[3],
        ],
    ),
    (
        "Search",
        &[
            ("ContainerID", true, "A_ARG_TYPE_ObjectID"),
            ("SearchCriteria", true, "A_ARG_TYPE_SearchCriteria"),
            ("Filter", true, "A_ARG_TYPE_Filter"),
            ("StartingIndex", true, "A_ARG_TYPE_Index"),
            ("RequestedCount", true, "A_ARG_TYPE_Count"),
            ("SortCriteria", true, "A_ARG_TYPE_SortCriteria"),
            LISTING[0],
            LISTING[1],
            LISTING[2],
            LISTING[3],
        ],
    ),
];

const DIRECTORY_VARIABLES: &[Variable] = &[
    ("SearchCapabilities", "string", false),
    ("SortCapabilities", "string", false),
    ("SystemUpdateID", "ui4", true),
    ("A_ARG_TYPE_ObjectID", "string", false),
    ("A_ARG_TYPE_Result", "string", false),
    ("A_ARG_TYPE_BrowseFlag", "string", false),
    ("A_ARG_TYPE_SearchCriteria", "string", false),
    ("A_ARG_TYPE_Filter", "string", false),
    ("A_ARG_TYPE_SortCriteria", "string", false),
    ("A_ARG_TYPE_Index", "ui4", false),
    ("A_ARG_TYPE_Count", "ui4", false),
    ("A_ARG_TYPE_UpdateID", "ui4", false),
];

const CONNECTION_ACTIONS: &[Action] = &[
    ("GetProtocolInfo", &[("Source", false, "SourceProtocolInfo"), ("Sink", false, "SinkProtocolInfo")]),
    ("GetCurrentConnectionIDs", &[("ConnectionIDs", false, "CurrentConnectionIDs")]),
    (
        "GetCurrentConnectionInfo",
        &[
            ("ConnectionID", true, "A_ARG_TYPE_ConnectionID"),
            ("RcsID", false, "A_ARG_TYPE_RcsID"),
            ("AVTransportID", false, "A_ARG_TYPE_AVTransportID"),
            ("ProtocolInfo", false, "A_ARG_TYPE_ProtocolInfo"),
            ("PeerConnectionManager", false, "A_ARG_TYPE_ConnectionManager"),
            ("PeerConnectionID", false, "A_ARG_TYPE_ConnectionID"),
            ("Direction", false, "A_ARG_TYPE_Direction"),
            ("Status", false, "A_ARG_TYPE_ConnectionStatus"),
        ],
    ),
];

const CONNECTION_VARIABLES: &[Variable] = &[
    ("SourceProtocolInfo", "string", true),
    ("SinkProtocolInfo", "string", true),
    ("CurrentConnectionIDs", "string", true),
    ("A_ARG_TYPE_ConnectionStatus", "string", false),
    ("A_ARG_TYPE_ConnectionManager", "string", false),
    ("A_ARG_TYPE_Direction", "string", false),
    ("A_ARG_TYPE_ProtocolInfo", "string", false),
    ("A_ARG_TYPE_ConnectionID", "i4", false),
    ("A_ARG_TYPE_AVTransportID", "i4", false),
    ("A_ARG_TYPE_RcsID", "i4", false),
];

/// The service description at `/ContentDirectory.xml` or `/ConnectionManager.xml`.
pub fn service(directory: bool) -> String {
    let (actions, variables) = if directory { (DIRECTORY_ACTIONS, DIRECTORY_VARIABLES) } else { (CONNECTION_ACTIONS, CONNECTION_VARIABLES) };
    let actions: String = actions
        .iter()
        .map(|(name, arguments)| {
            let arguments: String = arguments
                .iter()
                .map(|(name, goes_in, variable)| {
                    let direction = if *goes_in { "in" } else { "out" };
                    format!("<argument><name>{name}</name><direction>{direction}</direction><relatedStateVariable>{variable}</relatedStateVariable></argument>")
                })
                .collect();
            format!("<action><name>{name}</name><argumentList>{arguments}</argumentList></action>")
        })
        .collect();
    let variables: String = variables
        .iter()
        .map(|(name, kind, events)| {
            let events = if *events { "yes" } else { "no" };
            let allowed = if *name == "A_ARG_TYPE_BrowseFlag" {
                "<allowedValueList><allowedValue>BrowseMetadata</allowedValue><allowedValue>BrowseDirectChildren</allowedValue></allowedValueList>"
            } else {
                ""
            };
            format!("<stateVariable sendEvents=\"{events}\"><name>{name}</name><dataType>{kind}</dataType>{allowed}</stateVariable>")
        })
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<scpd xmlns=\"urn:schemas-upnp-org:service-1-0\"><specVersion><major>1</major><minor>0</minor>\
         </specVersion><actionList>{actions}</actionList><serviceStateTable>{variables}</serviceStateTable></scpd>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_are_read_from_a_request() {
        let body = "<s:Body><u:Browse><ObjectID>i5</ObjectID><Filter/><Sort></Sort><SearchCriteria a=\"1\">dc:title contains &quot;a&amp;b&quot;</SearchCriteria></u:Browse>";
        assert_eq!(argument(body, "ObjectID").as_deref(), Some("i5"));
        assert_eq!(argument(body, "Filter").as_deref(), Some(""));
        assert_eq!(argument(body, "Sort").as_deref(), Some(""));
        assert_eq!(argument(body, "SearchCriteria").as_deref(), Some("dc:title contains \"a&b\""));
        assert_eq!(argument(body, "Object"), None);
        assert_eq!(argument("<ObjectID>", "ObjectID"), None);
    }

    #[test]
    fn every_argument_has_a_declared_variable() {
        for (actions, variables) in [(DIRECTORY_ACTIONS, DIRECTORY_VARIABLES), (CONNECTION_ACTIONS, CONNECTION_VARIABLES)] {
            for (action, arguments) in actions {
                for (_, _, variable) in *arguments {
                    assert!(variables.iter().any(|v| v.0 == *variable), "{action} uses {variable}");
                }
            }
        }
    }
}
