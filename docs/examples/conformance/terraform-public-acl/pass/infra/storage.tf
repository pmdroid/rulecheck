resource "storage_bucket" "logs" {
  name = "acme-logs"
  acl  = "private"
  # acl = "public-read" was removed in the audit
}
