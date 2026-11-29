variable "bucket_acl" {
  default = "public-read"
}

resource "storage_bucket" "logs" {
  name = "acme-logs"
  acl  = var.bucket_acl
}
