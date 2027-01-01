//! Convert only Deezer's pinned 4stems v1.4.0 checkpoint. Its single shard
//! stores the dense tensors in lexicographic key order followed by global_step.
//! Verify the complete shard before relying on that release-specific layout.
use anyhow::{Context, Result, ensure};
use onnx_protobuf::{attribute_proto::AttributeType, tensor_shape_proto::Dimension, *};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, io::BufWriter, path::PathBuf};

const SHA256: &str = "3823e0ef50835cca3907c386dc9667a6a9af77b40a20c3ab845a8d6c9592255d";
const ENCODER: [usize; 7] = [2, 16, 32, 64, 128, 256, 512];
const DECODER: [usize; 6] = [256, 128, 64, 32, 16, 1];

fn layer(kind: &str, i: usize) -> String {
    if i == 0 {
        kind.into()
    } else {
        format!("{kind}_{i}")
    }
}

fn layout() -> BTreeMap<String, Vec<usize>> {
    let mut shapes = BTreeMap::new();
    for branch in 0..4 {
        for (i, &n) in ENCODER[1..].iter().chain(DECODER.iter()).enumerate() {
            let name = layer("batch_normalization", 12 * branch + i);
            for param in ["beta", "gamma", "moving_mean", "moving_variance"] {
                shapes.insert(format!("{name}/{param}"), vec![n]);
            }
        }
        for i in 0..6 {
            let name = layer("conv2d", 7 * branch + i);
            shapes.insert(
                format!("{name}/kernel"),
                vec![5, 5, ENCODER[i], ENCODER[i + 1]],
            );
            shapes.insert(format!("{name}/bias"), vec![ENCODER[i + 1]]);
            let name = layer("conv2d_transpose", 6 * branch + i);
            let input = if i == 0 { 512 } else { 2 * DECODER[i - 1] };
            shapes.insert(format!("{name}/kernel"), vec![5, 5, DECODER[i], input]);
            shapes.insert(format!("{name}/bias"), vec![DECODER[i]]);
        }
        let name = layer("conv2d", 7 * branch + 6);
        shapes.insert(format!("{name}/kernel"), vec![4, 4, 1, 2]);
        shapes.insert(format!("{name}/bias"), vec![2]);
    }
    shapes
}

fn weights(bytes: &[u8]) -> Result<Vec<TensorProto>> {
    ensure!(
        format!("{:x}", Sha256::digest(bytes)) == SHA256,
        "Expected Deezer 4stems v1.4.0 model.data shard"
    );
    let mut offset = 0;
    let mut tensors = vec![];
    for (name, shape) in layout() {
        let size = shape.iter().product::<usize>() * 4;
        let src = bytes
            .get(offset..offset + size)
            .context("Incorrect tensor layout")?;
        offset += size;
        // The last encoder layer skips batch normalization during inference.
        if (0..4)
            .any(|n| name.starts_with(&format!("{}/", layer("batch_normalization", 12 * n + 5))))
        {
            continue;
        }
        let mut tensor = TensorProto {
            name,
            data_type: 1,
            ..Default::default()
        };
        if let &[h, w, a, b] = shape.as_slice() {
            // TensorFlow HWIO -> ONNX OIHW. For transposed convolutions
            // both frameworks swap the input and output channel roles.
            tensor.dims = vec![b as i64, a as i64, h as i64, w as i64];
            let mut raw = Vec::with_capacity(size);
            for j in 0..b {
                for i in 0..a {
                    for xy in 0..h * w {
                        let p = ((xy * a + i) * b + j) * 4;
                        raw.extend_from_slice(&src[p..p + 4]);
                    }
                }
            }
            tensor.raw_data = raw;
        } else {
            tensor.dims = vec![shape[0] as i64];
            tensor.raw_data = src.to_vec();
        }
        tensors.push(tensor);
    }
    ensure!(offset + 8 == bytes.len(), "Unexpected end of checkpoint");
    Ok(tensors)
}

fn value(name: &str, batch: i64) -> ValueInfoProto {
    let mut value = ValueInfoProto {
        name: name.into(),
        ..Default::default()
    };
    let tensor = value.type_.mut_or_insert_default().mut_tensor_type();
    tensor.elem_type = 1;
    for n in [batch, 2, 512, 1024] {
        let mut d = Dimension::new();
        d.set_dim_value(n);
        tensor.shape.mut_or_insert_default().dim.push(d);
    }
    value
}
fn ints(name: &str, v: &[i64]) -> AttributeProto {
    AttributeProto {
        name: name.into(),
        type_: AttributeType::INTS.into(),
        ints: v.to_vec(),
        ..Default::default()
    }
}
fn axis(i: i64) -> AttributeProto {
    AttributeProto {
        name: "axis".into(),
        type_: AttributeType::INT.into(),
        i,
        ..Default::default()
    }
}
fn op(
    g: &mut GraphProto,
    kind: &str,
    input: Vec<String>,
    attribute: Vec<AttributeProto>,
) -> String {
    let name = format!("{}_{}", kind, g.node.len());
    g.node.push(NodeProto {
        op_type: kind.into(),
        name: name.clone(),
        input,
        output: vec![name.clone()],
        attribute,
        ..Default::default()
    });
    name
}
fn conv(g: &mut GraphProto, x: String, name: String, transpose: bool, last: bool) -> String {
    let attr = if last {
        vec![ints("dilations", &[2, 2]), ints("pads", &[3, 3, 3, 3])]
    } else {
        vec![ints("strides", &[2, 2]), ints("pads", &[1, 1, 2, 2])]
    };
    op(
        g,
        if transpose { "ConvTranspose" } else { "Conv" },
        vec![x, format!("{name}/kernel"), format!("{name}/bias")],
        attr,
    )
}
fn norm(g: &mut GraphProto, x: String, i: usize) -> String {
    let name = layer("batch_normalization", i);
    let mut args = vec![x];
    args.extend(["gamma", "beta", "moving_mean", "moving_variance"].map(|p| format!("{name}/{p}")));
    let epsilon = AttributeProto {
        name: "epsilon".into(),
        type_: AttributeType::FLOAT.into(),
        f: 0.001,
        ..Default::default()
    };
    op(g, "BatchNormalization", args, vec![epsilon])
}
fn branch(g: &mut GraphProto, n: usize) -> String {
    let mut x = "magnitude".to_string();
    let mut skip = vec![];
    for i in 0..6 {
        x = conv(g, x, layer("conv2d", 7 * n + i), false, false);
        if i < 5 {
            skip.push(x.clone());
            x = norm(g, x, 12 * n + i);
            x = op(g, "Elu", vec![x], vec![]);
        }
    }
    for i in 0..6 {
        x = conv(g, x, layer("conv2d_transpose", 6 * n + i), true, false);
        x = op(g, "Elu", vec![x], vec![]);
        x = norm(g, x, 12 * n + 6 + i);
        if let Some(bridge) = skip.pop() {
            x = op(g, "Concat", vec![bridge, x], vec![axis(1)]);
        }
    }
    x = conv(g, x, layer("conv2d", 7 * n + 6), false, true);
    op(g, "Sigmoid", vec![x], vec![])
}
fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let source = PathBuf::from(args.next().context("Specify the model.data shard")?);
    let destination = PathBuf::from(args.next().context("Specify the output ONNX file")?);
    let mut graph = GraphProto {
        name: "Spleeter 4stems".into(),
        input: vec![value("magnitude", 1)],
        initializer: weights(&fs::read(source)?)?,
        ..Default::default()
    };
    let masks = (0..4).map(|n| branch(&mut graph, n)).collect();
    let output = op(&mut graph, "Concat", masks, vec![axis(0)]);
    graph.output.push(value(&output, 4));
    let model = ModelProto {
        ir_version: 8,
        producer_name: "BTrack Studio".into(),
        opset_import: vec![OperatorSetIdProto {
            version: 17,
            ..Default::default()
        }],
        graph: Some(graph).into(),
        ..Default::default()
    };
    let mut out = BufWriter::new(fs::File::create_new(destination)?);
    model.write_to_writer(&mut out)?;
    out.into_inner()?.sync_all()?;
    Ok(())
}
