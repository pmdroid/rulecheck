# Repeated nested blocks and a repeated top-level block with equal labels.
resource "firewall" "web" {
  ingress {
    port = 80
  }
  ingress {
    port = 443
  }
  lifecycle {
    prevent_destroy = true
  }
}

resource "server" "app" {
  provisioner "local-exec" {
    command = "echo one"
  }
  provisioner "local-exec" {
    command = "echo two"
  }
}

# HCL accepts the same type and labels twice in one body; Terraform rejects
# it later. A file-level check sees both.
module "vpc" {
  source = "acme/vpc/cloud"
}

module "vpc" {
  source  = "acme/vpc/cloud"
  version = "2.0.0"
}
