-- 数据库版本 5 的样本（虚构数据，由版本 4 的样本升级而来，已通过的一笔提交过两次）。已冻结，不能修改。
BEGIN TRANSACTION;
CREATE TABLE audit(id INTEGER PRIMARY KEY, at TEXT NOT NULL, actor TEXT NOT NULL, text TEXT NOT NULL);
INSERT INTO "audit" VALUES(1,'2026-12-18 06:16:17','命令行','添加 member@example.edu');
INSERT INTO "audit" VALUES(2,'2026-12-18 06:16:17','命令行','添加 finance@example.edu');
INSERT INTO "audit" VALUES(3,'2026-12-18 06:16:17','命令行','添加 admin@example.edu');
INSERT INTO "audit" VALUES(4,'2026-12-18 06:16:17','命令行','为 member@example.edu 生成 client-token');
INSERT INTO "audit" VALUES(5,'2026-12-18 06:16:17','命令行','为 finance@example.edu 生成 client-token');
INSERT INTO "audit" VALUES(6,'2026-12-18 06:16:20','finance@example.edu','补录汇率 2026-12-01 CNY = 1.0832，更新 0 笔');
INSERT INTO "audit" VALUES(7,'2026-12-18 19:31:28','命令行','为 finance@example.edu 生成 client-token');
INSERT INTO "audit" VALUES(8,'2026-12-18 21:28:46','命令行','为 finance@example.edu 生成 client-token');
CREATE TABLE categories(id TEXT PRIMARY KEY, name TEXT NOT NULL UNIQUE COLLATE NOCASE, pos INTEGER NOT NULL, archived INTEGER NOT NULL DEFAULT 0) WITHOUT ROWID;
INSERT INTO "categories" VALUES('daily','日常材料',3,0);
INSERT INTO "categories" VALUES('elec','Elec & Software 相关',2,0);
INSERT INTO "categories" VALUES('mech','Mech 相关',1,0);
CREATE TABLE deleted(id TEXT PRIMARY KEY, owner_id INTEGER NOT NULL, rev INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE events(
  id INTEGER PRIMARY KEY, payment_id TEXT NOT NULL REFERENCES payments(id) ON DELETE CASCADE,
  at TEXT NOT NULL, actor TEXT NOT NULL, text TEXT NOT NULL);
INSERT INTO "events" VALUES(1,'f6a7df76-6a46-4ab5-841e-4d944fefb693','2026-12-18 06:16:20','Chan Tai Man','提交 → 最终审核，HK$119.05，汇率 1.0832（Lee Siu Ming 录入：fixture）');
INSERT INTO "events" VALUES(2,'f6a7df76-6a46-4ab5-841e-4d944fefb693','2026-12-18 06:16:20','Lee Siu Ming','通过');
INSERT INTO "events" VALUES(3,'f6a7df76-6a46-4ab5-841e-4d944fefb693','2026-12-18 06:16:20','Lee Siu Ming','标记为已报销');
INSERT INTO "events" VALUES(4,'e2667766-b1d2-47a2-9422-eee809034f99','2026-12-18 06:16:20','Chan Tai Man','提交 → 最终审核，HK$119.05，汇率 1.0832（Lee Siu Ming 录入：fixture）');
INSERT INTO "events" VALUES(5,'e2667766-b1d2-47a2-9422-eee809034f99','2026-12-18 06:16:20','Lee Siu Ming','通过');
INSERT INTO "events" VALUES(6,'1a99c89f-5b70-4d13-8ea9-0d7ff7caa7c0','2026-12-18 06:16:20','Chan Tai Man','提交 → 最终审核，HK$119.05，汇率 1.0832（Lee Siu Ming 录入：fixture）');
INSERT INTO "events" VALUES(7,'1a99c89f-5b70-4d13-8ea9-0d7ff7caa7c0','2026-12-18 06:16:20','Lee Siu Ming','退回修改：原因：发票抬头不对');
INSERT INTO "events" VALUES(8,'c7dd869f-3e1f-489a-a1a6-5e16943dff25','2026-12-18 06:16:20','Chan Tai Man','提交 → 采购待批，HK$119.05，汇率 1.0832（Lee Siu Ming 录入：fixture）');
INSERT INTO "events" VALUES(9,'8ed00c2e-f08e-4622-883f-44ae61b30474','2026-12-18 06:16:20','Chan Tai Man','提交 → 采购待批，HK$119.05，汇率 1.0832（Lee Siu Ming 录入：fixture）');
INSERT INTO "events" VALUES(10,'8ed00c2e-f08e-4622-883f-44ae61b30474','2026-12-18 06:16:20','Lee Siu Ming','拒绝：原因：发票抬头不对');
INSERT INTO "events" VALUES(11,'f59c3a99-4313-4ed4-9690-7898d9b290d3','2026-12-18 06:16:20','Chan Tai Man','提交 → 最终审核，HK$109.90，汇率 1（港币无需折算）');
INSERT INTO "events" VALUES(12,'f6a7df76-6a46-4ab5-841e-4d944fefb693','2026-12-18 19:31:28','Lee Siu Ming','更改领域：未分类 → Mech 相关');
INSERT INTO "events" VALUES(13,'e2667766-b1d2-47a2-9422-eee809034f99','2026-12-18 19:31:28','Lee Siu Ming','更改领域：未分类 → Elec & Software 相关');
INSERT INTO "events" VALUES(14,'1a99c89f-5b70-4d13-8ea9-0d7ff7caa7c0','2026-12-18 19:31:28','Lee Siu Ming','更改领域：未分类 → 日常材料');
CREATE TABLE evidence(
  id TEXT PRIMARY KEY, payment_id TEXT NOT NULL REFERENCES payments(id) ON DELETE CASCADE,
  kind TEXT NOT NULL, sha256 TEXT NOT NULL, size INTEGER NOT NULL, created_at TEXT NOT NULL);
INSERT INTO "evidence" VALUES('c895be0f-9c2d-4a13-8baf-637097a7dfc8','f6a7df76-6a46-4ab5-841e-4d944fefb693','delivered','ba4d937ef614c52899c72f00aded662ff0d230c48d1410dfcac2591a2347717f',336,'2026-12-18 06:16:20');
INSERT INTO "evidence" VALUES('f323f051-f1af-4f73-aa63-070e7d3275a3','f6a7df76-6a46-4ab5-841e-4d944fefb693','payment','a6296fc0d9aab899e081bb8f5b7bdb9d0c8a0365d0ebece449877c74c58f5df1',334,'2026-12-18 06:16:20');
INSERT INTO "evidence" VALUES('8efe0eea-768b-4960-9e27-97d26a2842b2','f6a7df76-6a46-4ab5-841e-4d944fefb693','photo','2632d9c92d72a73fec16adb6384d33df5ea9af59cf1f0aac5b59f15424d9dd43',334,'2026-12-18 06:16:20');
INSERT INTO "evidence" VALUES('26ae6baa-fe09-4219-8e05-e5ac5986152b','e2667766-b1d2-47a2-9422-eee809034f99','delivered','a6296fc0d9aab899e081bb8f5b7bdb9d0c8a0365d0ebece449877c74c58f5df1',334,'2026-12-18 06:16:20');
INSERT INTO "evidence" VALUES('ca9c68ed-2281-4187-a077-d4fd04fc477a','e2667766-b1d2-47a2-9422-eee809034f99','payment','2632d9c92d72a73fec16adb6384d33df5ea9af59cf1f0aac5b59f15424d9dd43',334,'2026-12-18 06:16:20');
INSERT INTO "evidence" VALUES('3f12d341-54f0-4770-aaae-6917867ffd29','e2667766-b1d2-47a2-9422-eee809034f99','photo','9a610de3e46d2cea5142f1c3478191c6566160d91ea765eacf46b2025bac9131',335,'2026-12-18 06:16:20');
INSERT INTO "evidence" VALUES('e1c9f748-4e93-44aa-9e7b-e1d4c98c0915','1a99c89f-5b70-4d13-8ea9-0d7ff7caa7c0','delivered','9a610de3e46d2cea5142f1c3478191c6566160d91ea765eacf46b2025bac9131',335,'2026-12-18 06:16:20');
INSERT INTO "evidence" VALUES('c9000889-1734-4fe5-b81d-91474ebc6733','1a99c89f-5b70-4d13-8ea9-0d7ff7caa7c0','payment','48e03959cd6bf50044918e181a1a2cae3adb368d2f8f097499181dacbe119cf3',335,'2026-12-18 06:16:20');
INSERT INTO "evidence" VALUES('d3a42729-9c4e-4c36-8f47-d846adefd329','1a99c89f-5b70-4d13-8ea9-0d7ff7caa7c0','photo','a8467c8612a305a7f6094773d3c1ff7e234c616c12802485dc99441863bb5739',335,'2026-12-18 06:16:20');
INSERT INTO "evidence" VALUES('cd00323e-5c22-49a6-80bc-2d3d2b2b9e00','f59c3a99-4313-4ed4-9690-7898d9b290d3','delivered','a6296fc0d9aab899e081bb8f5b7bdb9d0c8a0365d0ebece449877c74c58f5df1',334,'2026-12-18 06:16:20');
INSERT INTO "evidence" VALUES('e23e5360-f68c-45cc-8b8f-7575373d7a17','f59c3a99-4313-4ed4-9690-7898d9b290d3','payment','2632d9c92d72a73fec16adb6384d33df5ea9af59cf1f0aac5b59f15424d9dd43',334,'2026-12-18 06:16:20');
INSERT INTO "evidence" VALUES('660ab945-94a4-460c-aea2-2c4bb8abe0b3','f59c3a99-4313-4ed4-9690-7898d9b290d3','photo','9a610de3e46d2cea5142f1c3478191c6566160d91ea765eacf46b2025bac9131',335,'2026-12-18 06:16:20');
CREATE TABLE fx_rates(
  date TEXT NOT NULL, currency TEXT NOT NULL, rate TEXT NOT NULL, source TEXT NOT NULL, note TEXT NOT NULL,
  fetched_at TEXT NOT NULL, PRIMARY KEY(date, currency)) WITHOUT ROWID;
INSERT INTO "fx_rates" VALUES('2026-12-01','CNY','1.0832','manual','Lee Siu Ming 录入：fixture','2026-12-18 06:16:20');
CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
INSERT INTO "meta" VALUES('epoch','bb9e087f-1128-4722-ae5a-cd762846e355');
INSERT INTO "meta" VALUES('rev','33');
INSERT INTO "meta" VALUES('seq','6');
CREATE TABLE payments(
  id TEXT PRIMARY KEY, owner_id INTEGER NOT NULL REFERENCES users(id), kind TEXT NOT NULL, status TEXT NOT NULL,
  seq INTEGER UNIQUE, platform TEXT NOT NULL, platform_other TEXT NOT NULL, txn_date TEXT NOT NULL,
  currency TEXT NOT NULL, pay_method TEXT NOT NULL, card_no TEXT NOT NULL,
  delivery_fee TEXT NOT NULL, adjustment TEXT NOT NULL, note TEXT NOT NULL,
  rate TEXT, rate_source TEXT NOT NULL DEFAULT 'pending', rate_note TEXT NOT NULL DEFAULT '',
  purchase_approved INTEGER NOT NULL DEFAULT 0, approved_hkd TEXT,
  version INTEGER NOT NULL, rev INTEGER NOT NULL, updated_at TEXT NOT NULL, category TEXT NOT NULL DEFAULT '', submission_id INTEGER REFERENCES submissions(id));
INSERT INTO "payments" VALUES('f6a7df76-6a46-4ab5-841e-4d944fefb693',1,'reimburse','paid',1,'TB','','2026-12-01','CNY','alipay_hk','','8','-2.5','样本备注','1.0832','manual','Lee Siu Ming 录入：fixture',0,NULL,5,31,'2026-12-18 19:31:28','mech',NULL);
INSERT INTO "payments" VALUES('e2667766-b1d2-47a2-9422-eee809034f99',1,'reimburse','approved',2,'OT','Example Shop','2026-12-01','CNY','card','1234','8','-2.5','样本备注','1.0832','manual','Lee Siu Ming 录入：fixture',0,NULL,4,32,'2026-12-18 19:31:28','elec',2);
INSERT INTO "payments" VALUES('1a99c89f-5b70-4d13-8ea9-0d7ff7caa7c0',1,'reimburse','returned',3,'TB','','2026-12-01','CNY','alipay_hk','','8','-2.5','样本备注','1.0832','manual','Lee Siu Ming 录入：fixture',0,NULL,4,33,'2026-12-18 19:31:28','daily',NULL);
INSERT INTO "payments" VALUES('c7dd869f-3e1f-489a-a1a6-5e16943dff25',1,'purchase','submitted',4,'TB','','2026-12-01','CNY','alipay_hk','','8','-2.5','样本备注','1.0832','manual','Lee Siu Ming 录入：fixture',0,NULL,2,21,'2026-12-18 06:16:20','',NULL);
INSERT INTO "payments" VALUES('8ed00c2e-f08e-4622-883f-44ae61b30474',1,'purchase','rejected',5,'TB','','2026-12-01','CNY','alipay_hk','','8','-2.5','样本备注','1.0832','manual','Lee Siu Ming 录入：fixture',0,NULL,3,24,'2026-12-18 06:16:20','',NULL);
INSERT INTO "payments" VALUES('b381740b-98be-404a-b094-14db11491448',1,'reimburse','draft',NULL,'TB','','2026-12-01','CNY','alipay_hk','','8','-2.5','样本备注',NULL,'pending','',0,NULL,1,25,'2026-12-18 06:16:20','',NULL);
INSERT INTO "payments" VALUES('f59c3a99-4313-4ed4-9690-7898d9b290d3',1,'reimburse','final_review',6,'TB','','2026-12-01','HKD','alipay_hk','','8','-2.5','样本备注','1','hkd','港币无需折算',0,NULL,2,30,'2026-12-18 06:16:20','',NULL);
CREATE TABLE products(
  payment_id TEXT NOT NULL REFERENCES payments(id) ON DELETE CASCADE, pos INTEGER NOT NULL,
  title TEXT NOT NULL, url TEXT NOT NULL, PRIMARY KEY(payment_id, pos)) WITHOUT ROWID;
INSERT INTO "products" VALUES('1a99c89f-5b70-4d13-8ea9-0d7ff7caa7c0',0,'样本：退回修改','https://example.com/item/1');
INSERT INTO "products" VALUES('1a99c89f-5b70-4d13-8ea9-0d7ff7caa7c0',1,'第二件商品 【包邮】 全角符号～','https://example.com/item/2');
INSERT INTO "products" VALUES('8ed00c2e-f08e-4622-883f-44ae61b30474',0,'样本：已拒绝','https://example.com/item/1');
INSERT INTO "products" VALUES('8ed00c2e-f08e-4622-883f-44ae61b30474',1,'第二件商品 【包邮】 全角符号～','https://example.com/item/2');
INSERT INTO "products" VALUES('b381740b-98be-404a-b094-14db11491448',0,'样本：草稿','https://example.com/item/1');
INSERT INTO "products" VALUES('b381740b-98be-404a-b094-14db11491448',1,'第二件商品 【包邮】 全角符号～','https://example.com/item/2');
INSERT INTO "products" VALUES('c7dd869f-3e1f-489a-a1a6-5e16943dff25',0,'样本：采购待批','https://example.com/item/1');
INSERT INTO "products" VALUES('c7dd869f-3e1f-489a-a1a6-5e16943dff25',1,'第二件商品 【包邮】 全角符号～','https://example.com/item/2');
INSERT INTO "products" VALUES('e2667766-b1d2-47a2-9422-eee809034f99',0,'样本：已通过','https://example.com/item/1');
INSERT INTO "products" VALUES('e2667766-b1d2-47a2-9422-eee809034f99',1,'第二件商品 【包邮】 全角符号～','https://example.com/item/2');
INSERT INTO "products" VALUES('f59c3a99-4313-4ed4-9690-7898d9b290d3',0,'样本：港币','https://example.com/item/1');
INSERT INTO "products" VALUES('f59c3a99-4313-4ed4-9690-7898d9b290d3',1,'第二件商品 【包邮】 全角符号～','https://example.com/item/2');
INSERT INTO "products" VALUES('f6a7df76-6a46-4ab5-841e-4d944fefb693',0,'样本：已报销','https://example.com/item/1');
INSERT INTO "products" VALUES('f6a7df76-6a46-4ab5-841e-4d944fefb693',1,'第二件商品 【包邮】 全角符号～','https://example.com/item/2');
CREATE TABLE recovery_codes(user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE, hash TEXT NOT NULL, PRIMARY KEY(user_id, hash)) WITHOUT ROWID;
INSERT INTO "recovery_codes" VALUES(3,'59158e9f11434e40f5af83230f07877ecf9acd90b9fbeb6002a5e836b6edecee');
CREATE TABLE sessions(
  token_hash TEXT PRIMARY KEY, user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  scope TEXT NOT NULL, created_at TEXT NOT NULL, expires_at INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE skus(
  payment_id TEXT NOT NULL, product_pos INTEGER NOT NULL, pos INTEGER NOT NULL,
  specs TEXT NOT NULL, qty INTEGER NOT NULL, unit_price TEXT, url TEXT NOT NULL,
  PRIMARY KEY(payment_id, product_pos, pos),
  FOREIGN KEY(payment_id, product_pos) REFERENCES products(payment_id, pos) ON DELETE CASCADE) WITHOUT ROWID;
INSERT INTO "skus" VALUES('1a99c89f-5b70-4d13-8ea9-0d7ff7caa7c0',0,0,'[{"name":"","value":"M3"},{"name":"","value":"10mm"},{"name":"","value":""}]',10,'0.25','');
INSERT INTO "skus" VALUES('1a99c89f-5b70-4d13-8ea9-0d7ff7caa7c0',0,1,'[{"name":"规格","value":"M2"}]',4,'0.5','');
INSERT INTO "skus" VALUES('1a99c89f-5b70-4d13-8ea9-0d7ff7caa7c0',1,0,'[{"name":"","value":"标准"}]',1,'99.9','');
INSERT INTO "skus" VALUES('8ed00c2e-f08e-4622-883f-44ae61b30474',0,0,'[{"name":"","value":"M3"},{"name":"","value":"10mm"},{"name":"","value":""}]',10,'0.25','');
INSERT INTO "skus" VALUES('8ed00c2e-f08e-4622-883f-44ae61b30474',0,1,'[{"name":"规格","value":"M2"}]',4,'0.5','');
INSERT INTO "skus" VALUES('8ed00c2e-f08e-4622-883f-44ae61b30474',1,0,'[{"name":"","value":"标准"}]',1,'99.9','');
INSERT INTO "skus" VALUES('b381740b-98be-404a-b094-14db11491448',0,0,'[{"name":"","value":"M3"},{"name":"","value":"10mm"},{"name":"","value":""}]',10,'0.25','');
INSERT INTO "skus" VALUES('b381740b-98be-404a-b094-14db11491448',0,1,'[{"name":"规格","value":"M2"}]',4,'0.5','');
INSERT INTO "skus" VALUES('b381740b-98be-404a-b094-14db11491448',1,0,'[{"name":"","value":"标准"}]',1,'99.9','');
INSERT INTO "skus" VALUES('c7dd869f-3e1f-489a-a1a6-5e16943dff25',0,0,'[{"name":"","value":"M3"},{"name":"","value":"10mm"},{"name":"","value":""}]',10,'0.25','');
INSERT INTO "skus" VALUES('c7dd869f-3e1f-489a-a1a6-5e16943dff25',0,1,'[{"name":"规格","value":"M2"}]',4,'0.5','');
INSERT INTO "skus" VALUES('c7dd869f-3e1f-489a-a1a6-5e16943dff25',1,0,'[{"name":"","value":"标准"}]',1,'99.9','');
INSERT INTO "skus" VALUES('e2667766-b1d2-47a2-9422-eee809034f99',0,0,'[{"name":"","value":"M3"},{"name":"","value":"10mm"},{"name":"","value":""}]',10,'0.25','');
INSERT INTO "skus" VALUES('e2667766-b1d2-47a2-9422-eee809034f99',0,1,'[{"name":"规格","value":"M2"}]',4,'0.5','');
INSERT INTO "skus" VALUES('e2667766-b1d2-47a2-9422-eee809034f99',1,0,'[{"name":"","value":"标准"}]',1,'99.9','');
INSERT INTO "skus" VALUES('f59c3a99-4313-4ed4-9690-7898d9b290d3',0,0,'[{"name":"","value":"M3"},{"name":"","value":"10mm"},{"name":"","value":""}]',10,'0.25','');
INSERT INTO "skus" VALUES('f59c3a99-4313-4ed4-9690-7898d9b290d3',0,1,'[{"name":"规格","value":"M2"}]',4,'0.5','');
INSERT INTO "skus" VALUES('f59c3a99-4313-4ed4-9690-7898d9b290d3',1,0,'[{"name":"","value":"标准"}]',1,'99.9','');
INSERT INTO "skus" VALUES('f6a7df76-6a46-4ab5-841e-4d944fefb693',0,0,'[{"name":"","value":"M3"},{"name":"","value":"10mm"},{"name":"","value":""}]',10,'0.25','');
INSERT INTO "skus" VALUES('f6a7df76-6a46-4ab5-841e-4d944fefb693',0,1,'[{"name":"规格","value":"M2"}]',4,'0.5','');
INSERT INTO "skus" VALUES('f6a7df76-6a46-4ab5-841e-4d944fefb693',1,0,'[{"name":"","value":"标准"}]',1,'99.9','');
CREATE TABLE submission_items(submission_id INTEGER NOT NULL REFERENCES submissions(id), payment_id TEXT NOT NULL REFERENCES payments(id), PRIMARY KEY(submission_id, payment_id)) WITHOUT ROWID;
INSERT INTO "submission_items" VALUES(1,'e2667766-b1d2-47a2-9422-eee809034f99');
INSERT INTO "submission_items" VALUES(2,'e2667766-b1d2-47a2-9422-eee809034f99');
CREATE TABLE submissions(id INTEGER PRIMARY KEY, department TEXT NOT NULL, no INTEGER NOT NULL, at TEXT NOT NULL, actor TEXT NOT NULL, UNIQUE(department, no));
INSERT INTO "submissions" VALUES(1,'MIT',1,'2026-12-21 11:00:00','Lee Siu Ming');
INSERT INTO "submissions" VALUES(2,'MIT',2,'2026-12-21 12:00:00','Lee Siu Ming');
CREATE TABLE totp(user_id INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE, secret TEXT NOT NULL, enabled INTEGER NOT NULL DEFAULT 0, last_step INTEGER NOT NULL DEFAULT 0, created_at TEXT NOT NULL);
INSERT INTO "totp" VALUES(3,'GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ',1,0,'2026-12-18 20:00:00');
CREATE TABLE users(
  id INTEGER PRIMARY KEY, email TEXT NOT NULL UNIQUE COLLATE NOCASE, google_sub TEXT UNIQUE,
  name TEXT NOT NULL, abbr TEXT NOT NULL UNIQUE COLLATE NOCASE,
  is_finance INTEGER NOT NULL DEFAULT 0, is_admin INTEGER NOT NULL DEFAULT 0, disabled INTEGER NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL, is_sysadmin INTEGER NOT NULL DEFAULT 0);
INSERT INTO "users" VALUES(1,'member@example.edu',NULL,'Chan Tai Man','CHA',0,0,0,'2026-12-18 06:16:17',0);
INSERT INTO "users" VALUES(2,'finance@example.edu',NULL,'Lee Siu Ming','LEE',1,0,0,'2026-12-18 06:16:17',0);
INSERT INTO "users" VALUES(3,'admin@example.edu',NULL,'Wong Ka Yan','WON',0,1,0,'2026-12-18 06:16:17',1);
CREATE INDEX payments_rev ON payments(rev);
CREATE INDEX evidence_payment ON evidence(payment_id);
CREATE INDEX events_payment ON events(payment_id);
COMMIT;
PRAGMA user_version=5;
