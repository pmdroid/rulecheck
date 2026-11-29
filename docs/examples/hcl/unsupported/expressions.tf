variable "bucket_acl" {
  type    = string
  default = "public-read"
}

resource "storage_bucket" "a" { acl = var.bucket_acl }
resource "storage_bucket" "b" { acl = local.acl }
resource "storage_bucket" "c" { acl = lower("PUBLIC-READ") }
resource "storage_bucket" "d" { acl = "public-${var.mode}" }
resource "storage_bucket" "e" { acl = var.public ? "public-read" : "private" }
resource "storage_bucket" "f" { acl = ("public-read") }
resource "storage_bucket" "g" { acl = "%{if true}public-read%{endif}" }
resource "storage_bucket" "h" { tags = { for k, v in var.tags : k => v } }
resource "storage_bucket" "i" { names = var.buckets[*].name }
resource "storage_bucket" "j" { size = 1 + 1 }
resource "storage_bucket" "k" { tags = { (var.key) = "x" } }
resource "storage_bucket" "l" {
  dynamic "ingress" {
    for_each = var.ports
    content {
      port = ingress.value
    }
  }
}
