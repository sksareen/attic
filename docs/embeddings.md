# Search by meaning

Attic embeds each conversation (title plus messages, first 512 tokens) with a small
local model and stores one vector per conversation. Hybrid search fuses keyword (FTS5)
and vector results with reciprocal rank fusion.

## The model

`bge-small-en-v1.5`, int8-quantized ONNX export from
[`Xenova/bge-small-en-v1.5`](https://huggingface.co/Xenova/bge-small-en-v1.5),
pinned to revision `ea104dacec62`. 34 MB, 384 dimensions, CLS pooling, run with
ONNX Runtime through [fastembed](https://github.com/Anush008/fastembed-rs).

```sh
attic model pull     # download once, verify SHA-256, embed the vault
attic model status   # installed? how much of the vault is embedded?
```

`attic model pull` is the only command that uses the network. Loading the model never
downloads anything: if the files are missing, Attic falls back to the hash stand-in
(`HashEmbedder`, shared words only) and `attic doctor` says so. The model loads on
first use, so `show`, `recent` and plain keyword search do not pay for it.

Vectors are stored with the model name. Switching models re-embeds on the next
import, search with `~`, or `attic model pull`.

## Semantic check

`attic-bench semantic` plants 40 hand-written conversations among 2,000 synthetic
ones and asks 40 paraphrased queries that share no content word (no common 5-letter
prefix, checked by a test) with their target. Keyword search cannot find them.

```sh
attic-bench semantic --model-home ~/.attic --min-ndcg 0.6
```

CI runs it in the `semantic` job and fails below nDCG@10 0.6.

## Bake-off (2026-12-17, 4-core Linux sandbox, no GPU)

| Model file | Size | nDCG@10 hybrid | Recall@10 | Embed 2,040 convs |
|---|---|---|---|---|
| Hash stand-in | 0 | 0.010 | 0.03 | 0.1 s |
| Xenova int8 (`model_quantized.onnx`), one text per call | 34 MB | **0.657** | 0.725 | **49 s** |
| Xenova fp32 (`model.onnx`), batches of 32 | 133 MB | 0.669 | 0.725 | 147 s |
| Qdrant static int8 (`model_optimized.onnx`), batches of 32 | 66 MB | 0.667 | 0.725 | 180 s |

The int8 export keeps quality within 0.01 of full precision at a quarter of the
download and a third of the time. It is dynamically quantized, so it runs one text
per call (batches would change each other's vectors); batching the others was slower
anyway because every batch pads to its longest text.

## Known limits

- Only the first 512 tokens of a conversation are embedded. Chunking long
  conversations is the next quality step.
- English model. A multilingual option can sit behind the same trait.
- Brute-force cosine over all vectors; fine to about 100k conversations.
