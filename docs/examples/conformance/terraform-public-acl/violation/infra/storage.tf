resource "storage_bucket" "logs" {
  name = "acme-logs"
  acl  = "public-read"
}
