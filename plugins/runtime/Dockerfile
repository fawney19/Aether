FROM golang:1.26-alpine AS builder
WORKDIR /src
COPY go.mod go.sum ./
RUN go mod download
COPY host ./host
COPY internal ./internal
COPY cmd/plugin-registry ./cmd/plugin-registry
RUN CGO_ENABLED=0 go build -trimpath -o /out/provider-plugin-host ./host && \
    CGO_ENABLED=0 go build -trimpath -o /out/plugin-registry ./cmd/plugin-registry

FROM alpine:3.23
RUN apk add --no-cache ca-certificates && \
    mkdir -p /var/lib/aether-provider-plugins /var/lib/aether-plugin-registry && \
    chown 65532:65532 /var/lib/aether-provider-plugins /var/lib/aether-plugin-registry
COPY --from=builder /out/provider-plugin-host /usr/local/bin/provider-plugin-host
COPY --from=builder /out/plugin-registry /usr/local/bin/plugin-registry
USER 65532:65532
ENTRYPOINT ["/usr/local/bin/provider-plugin-host"]
