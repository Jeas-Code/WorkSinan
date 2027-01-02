-- v42: 记忆命中时间独立追踪 + 记忆语义向量索引
-- 1) memory_items 新增 last_hit_at，将召回命中时间与内容编辑 updated_at 解耦，支撑衰减与陈旧归档
ALTER TABLE memory_items ADD COLUMN last_hit_at DATETIME;

-- 2) memory_embeddings 存储每条记忆的 Embedding 向量缓存，支持关键词+语义混合召回
CREATE TABLE IF NOT EXISTS memory_embeddings (
  memory_id    TEXT PRIMARY KEY,
  model        TEXT NOT NULL,
  content_hash TEXT NOT NULL,
  vector_blob  BLOB NOT NULL,
  dims         INTEGER NOT NULL,
  updated_at   DATETIME NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_memory_embeddings_model ON memory_embeddings(model);
