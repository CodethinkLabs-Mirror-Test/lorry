FROM public.ecr.aws/docker/library/python:3.12.0

# get kind
RUN curl -Lo /usr/local/bin/kind https://kind.sigs.k8s.io/dl/v0.26.0/kind-linux-amd64 \
    && chmod +x /usr/local/bin/kind

# get helm
RUN curl -fsSL -o /tmp/get_helm.sh https://raw.githubusercontent.com/helm/helm/main/scripts/get-helm-3 \
    && chmod +x /tmp/get_helm.sh \
    && /tmp/get_helm.sh

# get kubectl
RUN curl -Lo /usr/local/bin/kubectl https://dl.k8s.io/release/v1.32.1/bin/linux/amd64/kubectl \
    && chmod +x /usr/local/bin/kubectl

# get docker
RUN curl -Lo /tmp/docker.tgz https://download.docker.com/linux/static/stable/x86_64/docker-27.5.0.tgz \
    && tar --extract --file /tmp/docker.tgz --strip-components 1 --directory /usr/local/bin

RUN mkdir -p /etc/docker && echo "{ \"registry-mirrors\": [\"https://registry.dmz.codethink.co.uk\"] }" > /etc/docker/daemon.json

# copy in the tests themselves
RUN mkdir -p /tests
COPY . /tests

WORKDIR /tests

RUN pip install --no-cache-dir -r requirements.txt

ENTRYPOINT [ "/tests/run_test.py" ]

CMD [ "--do-setup", "--do-teardown" ]
