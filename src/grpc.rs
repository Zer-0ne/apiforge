//! gRPC client: server reflection (v1, fallback v1alpha) + unary calls using
//! prost-reflect dynamic messages (JSON request/response, no generated stubs).

use bytes::{Buf, BufMut};
use prost_reflect::prost::Message;
use prost_reflect::{DescriptorPool, DynamicMessage, MessageDescriptor};
use std::marker::PhantomData;
use std::time::{Duration, Instant};
use tonic::client::Grpc;
use tonic::codec::{Codec, DecodeBuf, Decoder, EncodeBuf, Encoder};
use tonic::codegen::http::uri::PathAndQuery;
use tonic::metadata::{MetadataKey, MetadataValue};
use tonic::transport::{Channel, Endpoint};
use tonic::{Request, Status};

// ---------------------------------------------------------------------------
// Data model
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct GrpcMethod {
    pub service: String,
    pub name: String,
    pub path: String,
    pub input_type: String,
    pub output_type: String,
    pub client_streaming: bool,
    pub server_streaming: bool,
    pub input: MessageDescriptor,
    pub output: MessageDescriptor,
}

impl GrpcMethod {
    pub fn streaming(&self) -> bool {
        self.client_streaming || self.server_streaming
    }
    pub fn kind_label(&self) -> &'static str {
        match (self.client_streaming, self.server_streaming) {
            (false, false) => "unary",
            (true, false) => "client streaming",
            (false, true) => "server streaming",
            (true, true) => "bidi streaming",
        }
    }
    /// Empty request template (all-default JSON, `{}`).
    pub fn request_template(&self) -> String {
        let _ = &self.input;
        if self.client_streaming {
            "[]".to_string()
        } else {
            "{}".to_string()
        }
    }
}

#[derive(Clone)]
pub struct GrpcSchema {
    pub target: String,
    pub services: Vec<String>,
    pub methods: Vec<GrpcMethod>,
}

impl GrpcSchema {
    pub fn methods_of(&self, service: &str) -> Vec<&GrpcMethod> {
        self.methods
            .iter()
            .filter(|m| m.service == service)
            .collect()
    }
    pub fn find_method(&self, path: &str) -> Option<&GrpcMethod> {
        self.methods.iter().find(|m| m.path == path)
    }
}

#[derive(Clone, Debug)]
pub struct GrpcCallResult {
    pub json: String,
    pub replies: usize,
    pub duration_ms: u64,
}

// ---------------------------------------------------------------------------
// Minimal protobuf wire helpers (just enough for reflection messages)
// ---------------------------------------------------------------------------

fn encode_varint(mut v: u64, out: &mut Vec<u8>) {
    loop {
        let byte = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(byte);
            break;
        }
        out.push(byte | 0x80);
    }
}

fn decode_varint(buf: &[u8], pos: &mut usize) -> Option<u64> {
    let mut result: u64 = 0;
    let mut shift = 0;
    while *pos < buf.len() && shift < 64 {
        let b = buf[*pos];
        *pos += 1;
        result |= ((b & 0x7f) as u64) << shift;
        if b & 0x80 == 0 {
            return Some(result);
        }
        shift += 7;
    }
    None
}

fn push_len_field(tag: u32, bytes: &[u8], out: &mut Vec<u8>) {
    encode_varint(((tag as u64) << 3) | 2, out);
    encode_varint(bytes.len() as u64, out);
    out.extend_from_slice(bytes);
}

enum PbVal<'a> {
    Varint(u64),
    Bytes(&'a [u8]),
    Other,
}

/// Iterate fields of a protobuf message. Returns (field_number, value).
fn pb_fields<'a>(buf: &'a [u8]) -> Vec<(u32, PbVal<'a>)> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < buf.len() {
        let Some(key) = decode_varint(buf, &mut pos) else {
            break;
        };
        let field = (key >> 3) as u32;
        let wire = (key & 7) as u8;
        match wire {
            0 => {
                let Some(v) = decode_varint(buf, &mut pos) else {
                    break;
                };
                out.push((field, PbVal::Varint(v)));
            }
            2 => {
                let Some(len) = decode_varint(buf, &mut pos) else {
                    break;
                };
                let len = len as usize;
                if pos + len > buf.len() {
                    break;
                }
                out.push((field, PbVal::Bytes(&buf[pos..pos + len])));
                pos += len;
            }
            1 => {
                if pos + 8 > buf.len() {
                    break;
                }
                out.push((field, PbVal::Other));
                pos += 8;
            }
            5 => {
                if pos + 4 > buf.len() {
                    break;
                }
                out.push((field, PbVal::Other));
                pos += 4;
            }
            _ => break,
        }
    }
    out
}

fn reflection_list_request() -> Vec<u8> {
    // ServerReflectionRequest { list_services = 7 } (empty string)
    let mut v = Vec::new();
    push_len_field(7, b"", &mut v);
    v
}

fn reflection_file_request(symbol: &str) -> Vec<u8> {
    // ServerReflectionRequest { file_containing_symbol = 4 }
    let mut v = Vec::new();
    push_len_field(4, symbol.as_bytes(), &mut v);
    v
}

enum ReflectionReply {
    List(Vec<String>),
    Files(Vec<Vec<u8>>),
    Error(String),
    Other,
}

fn parse_reflection_response(buf: &[u8]) -> Result<ReflectionReply, String> {
    for (field, val) in pb_fields(buf) {
        if let PbVal::Bytes(bytes) = val {
            match field {
                4 => {
                    // FileDescriptorResponse { repeated bytes file_descriptor_proto = 1 }
                    let mut files = Vec::new();
                    for (f2, v2) in pb_fields(bytes) {
                        if f2 == 1 {
                            if let PbVal::Bytes(fb) = v2 {
                                files.push(fb.to_vec());
                            }
                        }
                    }
                    return Ok(ReflectionReply::Files(files));
                }
                6 => {
                    // ListServiceResponse { repeated ServiceResponse service = 1 }
                    // ServiceResponse { string name = 1 }
                    let mut names = Vec::new();
                    for (f2, v2) in pb_fields(bytes) {
                        if f2 == 1 {
                            if let PbVal::Bytes(svc) = v2 {
                                for (f3, v3) in pb_fields(svc) {
                                    if f3 == 1 {
                                        if let PbVal::Bytes(n) = v3 {
                                            names.push(String::from_utf8_lossy(n).into_owned());
                                        }
                                    }
                                }
                            }
                        }
                    }
                    return Ok(ReflectionReply::List(names));
                }
                7 => {
                    // ErrorResponse { error_code = 1, error_message = 2 }
                    let mut code = 0u64;
                    let mut msg = String::new();
                    for (f2, v2) in pb_fields(bytes) {
                        match (f2, v2) {
                            (1, PbVal::Varint(c)) => code = c,
                            (2, PbVal::Bytes(m)) => msg = String::from_utf8_lossy(m).into_owned(),
                            _ => {}
                        }
                    }
                    return Ok(ReflectionReply::Error(format!(
                        "reflection error {code}: {msg}"
                    )));
                }
                _ => {}
            }
        }
    }
    Ok(ReflectionReply::Other)
}

// ---------------------------------------------------------------------------
// Tonic codecs: raw bytes (reflection) and prost messages (DynamicMessage)
// ---------------------------------------------------------------------------

struct RawEncoder;
impl Encoder for RawEncoder {
    type Item = Vec<u8>;
    type Error = Status;
    fn encode(&mut self, item: Vec<u8>, dst: &mut EncodeBuf<'_>) -> Result<(), Status> {
        dst.put_slice(&item);
        Ok(())
    }
}

struct RawDecoder;
impl Decoder for RawDecoder {
    type Item = Vec<u8>;
    type Error = Status;
    fn decode(&mut self, src: &mut DecodeBuf<'_>) -> Result<Option<Vec<u8>>, Status> {
        let mut buf = Vec::with_capacity(src.remaining());
        while src.has_remaining() {
            let chunk = src.chunk();
            let n = chunk.len();
            buf.extend_from_slice(chunk);
            src.advance(n);
        }
        Ok(Some(buf))
    }
}

#[derive(Clone, Copy, Default)]
struct RawCodec;
impl Codec for RawCodec {
    type Encode = Vec<u8>;
    type Decode = Vec<u8>;
    type Encoder = RawEncoder;
    type Decoder = RawDecoder;
    fn encoder(&mut self) -> RawEncoder {
        RawEncoder
    }
    fn decoder(&mut self) -> RawDecoder {
        RawDecoder
    }
}

struct ProstEncoder<T>(PhantomData<T>);
impl<T: Message> Encoder for ProstEncoder<T> {
    type Item = T;
    type Error = Status;
    fn encode(&mut self, item: T, dst: &mut EncodeBuf<'_>) -> Result<(), Status> {
        item.encode(dst)
            .map_err(|e| Status::internal(format!("encode failed: {e}")))
    }
}

struct DynDecoder {
    output: MessageDescriptor,
}
impl Decoder for DynDecoder {
    type Item = DynamicMessage;
    type Error = Status;
    fn decode(&mut self, src: &mut DecodeBuf<'_>) -> Result<Option<DynamicMessage>, Status> {
        let mut buf = Vec::with_capacity(src.remaining());
        while src.has_remaining() {
            let chunk = src.chunk();
            let n = chunk.len();
            buf.extend_from_slice(chunk);
            src.advance(n);
        }
        DynamicMessage::decode(self.output.clone(), buf.as_slice())
            .map(Some)
            .map_err(|e| Status::internal(format!("decode failed: {e}")))
    }
}

struct DynCodec {
    output: MessageDescriptor,
}
impl Codec for DynCodec {
    type Encode = DynamicMessage;
    type Decode = DynamicMessage;
    type Encoder = ProstEncoder<DynamicMessage>;
    type Decoder = DynDecoder;
    fn encoder(&mut self) -> ProstEncoder<DynamicMessage> {
        ProstEncoder(PhantomData)
    }
    fn decoder(&mut self) -> DynDecoder {
        DynDecoder {
            output: self.output.clone(),
        }
    }
}

// ---------------------------------------------------------------------------
// Reflection
// ---------------------------------------------------------------------------

/// Parse "key: value" lines (also comma/semicolon separated) into metadata pairs.
pub fn parse_metadata(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for raw in text.split(['\n', ',', ';']) {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            let k = k.trim();
            if !k.is_empty() {
                out.push((k.to_string(), v.trim().to_string()));
            }
        }
    }
    out
}

fn apply_metadata<T>(mut req: Request<T>, metadata: &[(String, String)]) -> Request<T> {
    for (k, v) in metadata {
        if let (Ok(key), Ok(val)) = (
            MetadataKey::from_bytes(k.to_ascii_lowercase().as_bytes()),
            MetadataValue::try_from(v.as_str()),
        ) {
            req.metadata_mut().insert(key, val);
        }
    }
    req
}

fn normalize_target(target: &str) -> String {
    let t = target.trim();
    if t.contains("://") {
        t.to_string()
    } else {
        format!("http://{t}")
    }
}

const PATH_V1: &str = "/grpc.reflection.v1.ServerReflection/ServerReflectionInfo";
const PATH_V1ALPHA: &str = "/grpc.reflection.v1alpha.ServerReflection/ServerReflectionInfo";

async fn reflection_roundtrip(
    channel: &Channel,
    version: &str,
    body: Vec<u8>,
    metadata: &[(String, String)],
) -> Result<Vec<u8>, String> {
    let path = if version == "v1" {
        PathAndQuery::from_static(PATH_V1)
    } else {
        PathAndQuery::from_static(PATH_V1ALPHA)
    };
    let mut grpc = Grpc::new(channel.clone());
    grpc.ready()
        .await
        .map_err(|e| format!("gRPC channel not ready: {e}"))?;
    // ServerReflectionInfo is a bidi stream: send one request and take the first response.
    let stream = tokio_stream::iter(vec![body]);
    let resp = grpc
        .client_streaming(
            apply_metadata(Request::new(stream), metadata),
            path,
            RawCodec,
        )
        .await
        .map_err(|s| format!("{} ({})", s.message(), s.code()))?;
    Ok(resp.into_inner())
}

async fn fetch_schema_async(
    target: &str,
    metadata: &[(String, String)],
) -> Result<GrpcSchema, String> {
    let uri = normalize_target(target);
    let endpoint = Endpoint::from_shared(uri.clone())
        .map_err(|e| format!("Invalid target \"{uri}\": {e}"))?
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(20));
    let channel = endpoint
        .connect()
        .await
        .map_err(|e| format!("Could not connect to {uri}: {e}"))?;

    // 1) list services — try reflection v1, fall back to v1alpha
    let mut last_err = String::new();
    let mut listed: Option<(Vec<String>, &'static str)> = None;
    for ver in ["v1", "v1alpha"] {
        let ver_static: &'static str = if ver == "v1" { "v1" } else { "v1alpha" };
        match reflection_roundtrip(&channel, ver, reflection_list_request(), metadata).await {
            Ok(bytes) => match parse_reflection_response(&bytes)? {
                ReflectionReply::List(names) => {
                    listed = Some((names, ver_static));
                    break;
                }
                ReflectionReply::Error(m) => last_err = m,
                _ => last_err = "reflection returned an unexpected response".to_string(),
            },
            Err(e) => last_err = e,
        }
    }
    let Some((all_names, ver)) = listed else {
        return Err(format!(
            "Server reflection failed (is grpc.reflection enabled on the server?): {last_err}"
        ));
    };
    let services: Vec<String> = all_names
        .into_iter()
        .filter(|s| !s.starts_with("grpc.reflection.") && !s.starts_with("grpc.health."))
        .collect();
    if services.is_empty() {
        return Err("Reflection listed no application services".into());
    }

    // 2) fetch descriptors for every listed service
    let mut files: Vec<Vec<u8>> = Vec::new();
    for svc in &services {
        let bytes = reflection_roundtrip(&channel, ver, reflection_file_request(svc), metadata)
            .await
            .map_err(|e| format!("Descriptor request for {svc} failed: {e}"))?;
        match parse_reflection_response(&bytes)? {
            ReflectionReply::Files(fs) => {
                for f in fs {
                    if !files.contains(&f) {
                        files.push(f);
                    }
                }
            }
            ReflectionReply::Error(m) => return Err(format!("Descriptor request for {svc}: {m}")),
            _ => {}
        }
    }
    if files.is_empty() {
        return Err("Reflection returned no file descriptors".into());
    }
    // Wrap FileDescriptorProto bytes into a FileDescriptorSet (repeated file = 1)
    let mut fds = Vec::new();
    for f in &files {
        push_len_field(1, f, &mut fds);
    }
    let pool = DescriptorPool::decode(fds.as_slice())
        .map_err(|e| format!("Could not decode the reflected descriptors: {e}"))?;

    let mut methods: Vec<GrpcMethod> = Vec::new();
    for svc_name in &services {
        let Some(svc) = pool.get_service_by_name(svc_name) else {
            continue;
        };
        for m in svc.methods() {
            let path = format!("/{}/{}", svc.full_name(), m.name());
            methods.push(GrpcMethod {
                service: svc.full_name().to_string(),
                name: m.name().to_string(),
                path,
                input_type: m.input().full_name().to_string(),
                output_type: m.output().full_name().to_string(),
                client_streaming: m.is_client_streaming(),
                server_streaming: m.is_server_streaming(),
                input: m.input(),
                output: m.output(),
            });
        }
    }
    if methods.is_empty() {
        return Err("Reflected services have no methods".into());
    }
    Ok(GrpcSchema {
        target: uri,
        services,
        methods,
    })
}

/// Compile `.proto` source text locally (protox/prost) into descriptors and build a
/// schema bound to `target` — used when the server does not expose reflection.
pub fn fetch_schema_from_proto(target: &str, proto_source: &str) -> Result<GrpcSchema, String> {
    fetch_schema_from_proto_with_includes(target, proto_source, "")
}

/// Split an include-dirs string. `;` always separates; `:` separates too,
/// except that on Windows a single-letter segment before a `\` or `/` (or at
/// the end) is a drive prefix, so `C:\protos;D:/more` stays two dirs and
/// `C:\protos` stays one.
pub fn parse_proto_includes(list: &str) -> Vec<std::path::PathBuf> {
    let mut parts: Vec<String> = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = list.chars().collect();
    for (i, ch) in chars.iter().enumerate() {
        if *ch == ';' {
            parts.push(std::mem::take(&mut cur));
            continue;
        }
        if *ch == ':' {
            let drive = cfg!(windows)
                && cur.trim().chars().count() == 1
                && cur.trim().chars().all(|c| c.is_ascii_alphabetic())
                && matches!(chars.get(i + 1), Some('\\') | Some('/'));
            if !drive {
                parts.push(std::mem::take(&mut cur));
                continue;
            }
        }
        cur.push(*ch);
    }
    parts.push(cur);
    parts
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from)
        .collect()
}

/// Like `fetch_schema_from_proto`, but resolves `import "..."` statements from
/// the given include directories (in addition to the pasted file's temp dir).
pub fn fetch_schema_from_proto_with_includes(
    target: &str,
    proto_source: &str,
    includes: &str,
) -> Result<GrpcSchema, String> {
    if proto_source.trim().is_empty() {
        return Err("Paste .proto source first".into());
    }
    let uri = normalize_target(target);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("apiforge-proto-{}-{}", std::process::id(), nanos));
    std::fs::create_dir_all(&dir).map_err(|e| format!("Could not create temp dir: {e}"))?;
    let file = dir.join("input.proto");
    std::fs::write(&file, proto_source).map_err(|e| format!("Could not write proto file: {e}"))?;
    let user_includes = parse_proto_includes(includes);
    for inc in &user_includes {
        if !inc.is_dir() {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(format!(
                "Proto include dir does not exist: {}",
                inc.display()
            ));
        }
    }
    let compiled = {
        let mut incs: Vec<&std::path::Path> = vec![dir.as_path()];
        incs.extend(user_includes.iter().map(std::path::PathBuf::as_path));
        protox::compile([&file], incs)
    };
    let _ = std::fs::remove_dir_all(&dir);
    let fds = compiled.map_err(|e| format!("Proto compile failed:\n{e}"))?;
    let bytes = fds.encode_to_vec();
    let pool = DescriptorPool::decode(bytes.as_slice())
        .map_err(|e| format!("Could not load compiled descriptors: {e}"))?;
    let services: Vec<String> = pool.services().map(|s| s.full_name().to_string()).collect();
    if services.is_empty() {
        return Err("The .proto defines no services".into());
    }
    let methods = collect_methods(&pool, &services);
    if methods.is_empty() {
        return Err("The .proto services have no methods".into());
    }
    Ok(GrpcSchema {
        target: uri,
        services,
        methods,
    })
}

fn collect_methods(pool: &DescriptorPool, services: &[String]) -> Vec<GrpcMethod> {
    let mut methods = Vec::new();
    for svc_name in services {
        let Some(svc) = pool.get_service_by_name(svc_name) else {
            continue;
        };
        for m in svc.methods() {
            methods.push(GrpcMethod {
                service: svc.full_name().to_string(),
                name: m.name().to_string(),
                path: format!("/{}/{}", svc.full_name(), m.name()),
                input_type: m.input().full_name().to_string(),
                output_type: m.output().full_name().to_string(),
                client_streaming: m.is_client_streaming(),
                server_streaming: m.is_server_streaming(),
                input: m.input(),
                output: m.output(),
            });
        }
    }
    methods
}

/// Blocking: connect + reflect + load descriptors. Call from a worker thread or short sync action.
pub fn fetch_schema(target: &str, metadata: &[(String, String)]) -> Result<GrpcSchema, String> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("tokio runtime: {e}"))?;
    rt.block_on(fetch_schema_async(target, metadata))
}

// ---------------------------------------------------------------------------
// Unary invocation
// ---------------------------------------------------------------------------

fn decode_msg(desc: &MessageDescriptor, json: &str) -> Result<DynamicMessage, String> {
    let mut de = serde_json::Deserializer::from_str(json);
    DynamicMessage::deserialize(desc.clone(), &mut de)
        .map_err(|e| format!("Request JSON does not match {}: {e}", desc.full_name()))
}

async fn invoke_async(
    method: &GrpcMethod,
    target: &str,
    json_input: &str,
    metadata: &[(String, String)],
) -> Result<GrpcCallResult, String> {
    // Request payload: single JSON object for unary/server-streaming, JSON array for client/bidi streaming.
    let msgs: Vec<DynamicMessage> = if method.client_streaming {
        let arr: serde_json::Value = serde_json::from_str(json_input).map_err(|e| {
            format!(
                "For client/bidi streaming the request body must be a JSON array of messages: {e}"
            )
        })?;
        let items = arr
            .as_array()
            .ok_or("For client/bidi streaming the request body must be a JSON array of messages")?;
        if items.is_empty() {
            return Err("Provide at least one request message in the array".into());
        }
        let mut out = Vec::new();
        for v in items {
            let s = serde_json::to_string(v).map_err(|e| e.to_string())?;
            out.push(decode_msg(&method.input, &s)?);
        }
        out
    } else {
        vec![decode_msg(&method.input, json_input)?]
    };
    let uri = normalize_target(target);
    let endpoint = Endpoint::from_shared(uri.clone())
        .map_err(|e| format!("Invalid target \"{uri}\": {e}"))?
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(30));
    let channel = endpoint
        .connect()
        .await
        .map_err(|e| format!("Could not connect to {uri}: {e}"))?;
    let path = method
        .path
        .parse::<PathAndQuery>()
        .map_err(|e| format!("Bad method path {}: {e}", method.path))?;
    let mut grpc = Grpc::new(channel);
    grpc.ready()
        .await
        .map_err(|e| format!("gRPC channel not ready: {e}"))?;
    let codec = || DynCodec {
        output: method.output.clone(),
    };
    let status_err = |s: Status| -> String {
        let msg = s.message().to_string();
        let details = s.details().to_vec();
        if details.is_empty() {
            format!("{}: {}", s.code(), msg)
        } else {
            format!(
                "{}: {} ({})",
                s.code(),
                msg,
                String::from_utf8_lossy(&details)
            )
        }
    };
    let started = Instant::now();
    let mut replies: Vec<DynamicMessage> = Vec::new();
    match (method.client_streaming, method.server_streaming) {
        (false, false) => {
            let resp = grpc
                .unary(
                    apply_metadata(Request::new(msgs[0].clone()), metadata),
                    path,
                    codec(),
                )
                .await
                .map_err(status_err)?;
            replies.push(resp.into_inner());
        }
        (false, true) => {
            let mut stream = grpc
                .server_streaming(
                    apply_metadata(Request::new(msgs[0].clone()), metadata),
                    path,
                    codec(),
                )
                .await
                .map_err(status_err)?
                .into_inner();
            loop {
                match stream.message().await {
                    Ok(Some(m)) => replies.push(m),
                    Ok(None) => break,
                    Err(s) => return Err(status_err(s)),
                }
            }
        }
        (true, false) => {
            let resp = grpc
                .client_streaming(
                    apply_metadata(Request::new(tokio_stream::iter(msgs)), metadata),
                    path,
                    codec(),
                )
                .await
                .map_err(status_err)?;
            replies.push(resp.into_inner());
        }
        (true, true) => {
            let mut stream = grpc
                .streaming(
                    apply_metadata(Request::new(tokio_stream::iter(msgs)), metadata),
                    path,
                    codec(),
                )
                .await
                .map_err(status_err)?
                .into_inner();
            loop {
                match stream.message().await {
                    Ok(Some(m)) => replies.push(m),
                    Ok(None) => break,
                    Err(s) => return Err(status_err(s)),
                }
            }
        }
    }
    let duration_ms = started.elapsed().as_millis() as u64;
    let parts: Vec<String> = replies
        .iter()
        .map(|m| {
            serde_json::to_string_pretty(m)
                .map_err(|e| format!("Could not render response as JSON: {e}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let count = parts.len();
    let json = if count == 1 {
        parts[0].clone()
    } else {
        parts
            .iter()
            .enumerate()
            .map(|(i, p)| format!("# reply {}\n{p}", i + 1))
            .collect::<Vec<_>>()
            .join("\n\n")
    };
    Ok(GrpcCallResult {
        json,
        replies: count,
        duration_ms,
    })
}

/// Blocking unary call. `method.path` must come from the reflected schema.
pub fn invoke_unary(
    schema: &GrpcSchema,
    method_path: &str,
    json: &str,
    metadata: &[(String, String)],
) -> Result<GrpcCallResult, String> {
    let method = schema
        .find_method(method_path)
        .ok_or_else(|| format!("Unknown method {method_path} (run reflection again)"))?
        .clone();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("tokio runtime: {e}"))?;
    rt.block_on(invoke_async(&method, &schema.target, json, metadata))
}

// ---------------------------------------------------------------------------
// Tests (wire helpers + parsing)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn varint_roundtrip_and_requests() {
        let mut v = Vec::new();
        encode_varint(300, &mut v);
        assert_eq!(v, vec![0xac, 0x02]);
        let mut pos = 0;
        assert_eq!(decode_varint(&v, &mut pos), Some(300));
        assert_eq!(pos, 2);

        assert_eq!(reflection_list_request(), vec![0x3a, 0x00]);
        let req = reflection_file_request("pkg.Echo");
        assert_eq!(req[0], 0x22);
        assert_eq!(req[1], 8);
        assert_eq!(&req[2..], b"pkg.Echo");
    }

    #[test]
    fn parses_metadata_lines() {
        let md = parse_metadata(
            "x-api-key: abc123\nauthorization: Bearer tok\n# comment\nbad-line\nx-empty:",
        );
        assert_eq!(md.len(), 3);
        assert_eq!(md[0], ("x-api-key".into(), "abc123".into()));
        assert_eq!(md[1], ("authorization".into(), "Bearer tok".into()));
        assert_eq!(md[2], ("x-empty".into(), "".into()));
        assert!(parse_metadata(",").is_empty());
    }

    #[test]
    fn parses_list_services_and_files_and_errors() {
        // ServiceResponse { name = "pkg.Echo" } / { name = "grpc.reflection.v1.ServerReflection" }
        let mut svc1 = Vec::new();
        push_len_field(1, b"pkg.Echo", &mut svc1);
        let mut svc2 = Vec::new();
        push_len_field(1, b"grpc.reflection.v1.ServerReflection", &mut svc2);
        let mut list = Vec::new();
        push_len_field(1, &svc1, &mut list);
        push_len_field(1, &svc2, &mut list);
        let mut resp = Vec::new();
        push_len_field(6, &list, &mut resp);
        match parse_reflection_response(&resp).unwrap() {
            ReflectionReply::List(names) => {
                assert_eq!(
                    names,
                    vec![
                        "pkg.Echo".to_string(),
                        "grpc.reflection.v1.ServerReflection".to_string()
                    ]
                )
            }
            _ => panic!("expected list"),
        }

        // FileDescriptorResponse { file_descriptor_proto = [b"f1", b"f2"] }
        let mut fdr = Vec::new();
        push_len_field(1, b"f1", &mut fdr);
        push_len_field(1, b"f2", &mut fdr);
        let mut resp = Vec::new();
        push_len_field(4, &fdr, &mut resp);
        match parse_reflection_response(&resp).unwrap() {
            ReflectionReply::Files(fs) => assert_eq!(fs, vec![b"f1".to_vec(), b"f2".to_vec()]),
            _ => panic!("expected files"),
        }

        // ErrorResponse { error_code = 5, error_message = "symbol not found" }
        let mut er = Vec::new();
        encode_varint(8, &mut er);
        encode_varint(5, &mut er);
        push_len_field(2, b"symbol not found", &mut er);
        let mut resp = Vec::new();
        push_len_field(7, &er, &mut resp);
        match parse_reflection_response(&resp).unwrap() {
            ReflectionReply::Error(m) => assert!(m.contains("symbol not found"), "{m}"),
            _ => panic!("expected error"),
        }
        assert!(matches!(
            parse_reflection_response(&[]).unwrap(),
            ReflectionReply::Other
        ));
        assert_eq!(
            normalize_target("localhost:50051"),
            "http://localhost:50051"
        );
        assert_eq!(
            normalize_target("https://gs.example.com"),
            "https://gs.example.com"
        );
    }
}

#[cfg(test)]
mod proto_source_tests {
    use super::*;

    const SRC: &str = r#"syntax = "proto3";
package demo;
service Echo {
  rpc Say (Msg) returns (Msg);
  rpc Stream (stream Msg) returns (stream Msg);
}
message Msg {
  string text = 1;
  int32 count = 2;
}
"#;

    #[test]
    fn compiles_proto_source_into_methods_and_templates() {
        let sch = match fetch_schema_from_proto("http://localhost:50051", SRC) {
            Ok(s) => s,
            Err(e) => panic!("proto compile failed: {e}"),
        };
        assert_eq!(sch.target, "http://localhost:50051");
        assert_eq!(sch.services, vec!["demo.Echo"]);
        assert_eq!(sch.methods.len(), 2);
        assert_eq!(sch.methods[0].path, "/demo.Echo/Say");
        assert_eq!(sch.methods[0].input_type, "demo.Msg");
        assert_eq!(sch.methods[0].output_type, "demo.Msg");
        assert!(!sch.methods[0].client_streaming && !sch.methods[0].server_streaming);
        assert!(sch.methods[1].client_streaming && sch.methods[1].server_streaming);
        assert_eq!(sch.methods[0].request_template(), "{}");
        assert_eq!(sch.methods[1].request_template(), "[]");
    }

    #[test]
    fn proto_compile_errors_are_reported() {
        assert!(fetch_schema_from_proto("http://x", "").is_err());
        assert!(fetch_schema_from_proto("http://x", "not valid proto").is_err());
        let no_service = "syntax = \"proto3\"; message X { string a = 1; }";
        let err = match fetch_schema_from_proto("http://x", no_service) {
            Err(e) => e,
            Ok(_) => panic!("expected no-services error"),
        };
        assert!(err.contains("no services"), "{err}");
        let bad = "syntax = \"proto3\"; service S { rpc M (Missing) returns (Missing); }";
        assert!(fetch_schema_from_proto("http://x", bad).is_err());
    }

    #[test]
    fn proto_imports_resolve_from_include_dirs() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "apiforge-proto-inc-{}-{}",
            std::process::id(),
            nanos
        ));
        let shared = root.join("common");
        std::fs::create_dir_all(&shared).unwrap();
        std::fs::write(
            shared.join("types.proto"),
            "syntax = \"proto3\";\npackage common;\nmessage Item { string id = 1; }\n",
        )
        .unwrap();
        let main = r#"syntax = "proto3";
package demo;
import "common/types.proto";
service Svc { rpc Get (common.Item) returns (common.Item); }
"#;
        let inc = root.to_string_lossy().to_string();
        let sch = fetch_schema_from_proto_with_includes("http://localhost:50051", main, &inc)
            .expect("imported proto should compile");
        assert_eq!(sch.services, vec!["demo.Svc".to_string()]);
        assert_eq!(sch.methods[0].name, "Get");
        assert_eq!(sch.methods[0].input_type, "common.Item");
        // Multiple dirs separated by ':' are all searched; ';' also accepted.
        let inc2 = format!("{}:{}", root.display(), shared.display());
        assert!(fetch_schema_from_proto_with_includes("http://x", main, &inc2).is_ok());
        assert_eq!(parse_proto_includes(" /a : /b ; /c ").len(), 3);
        #[cfg(windows)]
        {
            let win = parse_proto_includes(r"C:\protos;D:/more;E:\");
            assert_eq!(win.len(), 3, "{win:?}");
            assert_eq!(win[0], std::path::PathBuf::from(r"C:\protos"));
        }
        #[cfg(not(windows))]
        assert_eq!(parse_proto_includes("/a:/b").len(), 2);
        // Missing include dir → clear error; missing import → compile error.
        let err =
            match fetch_schema_from_proto_with_includes("http://x", main, "/definitely/not/here") {
                Ok(_) => panic!("missing include dir should fail"),
                Err(e) => e,
            };
        assert!(err.contains("include dir"), "{err}");
        let err2 = match fetch_schema_from_proto_with_includes("http://x", main, "") {
            Ok(_) => panic!("missing import should fail"),
            Err(e) => e,
        };
        assert!(err2.contains("compile failed"), "{err2}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
