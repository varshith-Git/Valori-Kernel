from http import HTTPStatus
from typing import Any, Optional, Union

import httpx

from ... import errors
from ...client import AuthenticatedClient, Client
from ...models.ready_response import ReadyResponse
from ...types import Response


def _get_kwargs() -> dict[str, Any]:
    _kwargs: dict[str, Any] = {
        "method": "get",
        "url": "/ready",
    }

    return _kwargs


def _parse_response(
    *, client: Union[AuthenticatedClient, Client], response: httpx.Response
) -> Optional[ReadyResponse]:
    if response.status_code == 200:
        response_200 = ReadyResponse.from_dict(response.json())

        return response_200

    if response.status_code == 503:
        response_503 = ReadyResponse.from_dict(response.json())

        return response_503

    if client.raise_on_unexpected_status:
        raise errors.UnexpectedStatus(response.status_code, response.content)
    else:
        return None


def _build_response(
    *, client: Union[AuthenticatedClient, Client], response: httpx.Response
) -> Response[ReadyResponse]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    *,
    client: Union[AuthenticatedClient, Client],
) -> Response[ReadyResponse]:
    """Whether this node can serve traffic right now

     Always unauthenticated, independent of Prometheus/Grafana/Alloy — same rationale as /health.
    Distinct from /health: /health reports capacity (never 503s standalone below 100% pool fill); /ready
    answers only 'should a load balancer send traffic here right now.' Standalone recovery
    (WAL/snapshot/event-log replay) completes before the HTTP listener ever binds, so there is no post-
    bind 'still starting up' window to report here — capacity is the only dimension that applies.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ReadyResponse]
    """

    kwargs = _get_kwargs()

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)


def sync(
    *,
    client: Union[AuthenticatedClient, Client],
) -> Optional[ReadyResponse]:
    """Whether this node can serve traffic right now

     Always unauthenticated, independent of Prometheus/Grafana/Alloy — same rationale as /health.
    Distinct from /health: /health reports capacity (never 503s standalone below 100% pool fill); /ready
    answers only 'should a load balancer send traffic here right now.' Standalone recovery
    (WAL/snapshot/event-log replay) completes before the HTTP listener ever binds, so there is no post-
    bind 'still starting up' window to report here — capacity is the only dimension that applies.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ReadyResponse
    """

    return sync_detailed(
        client=client,
    ).parsed


async def asyncio_detailed(
    *,
    client: Union[AuthenticatedClient, Client],
) -> Response[ReadyResponse]:
    """Whether this node can serve traffic right now

     Always unauthenticated, independent of Prometheus/Grafana/Alloy — same rationale as /health.
    Distinct from /health: /health reports capacity (never 503s standalone below 100% pool fill); /ready
    answers only 'should a load balancer send traffic here right now.' Standalone recovery
    (WAL/snapshot/event-log replay) completes before the HTTP listener ever binds, so there is no post-
    bind 'still starting up' window to report here — capacity is the only dimension that applies.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ReadyResponse]
    """

    kwargs = _get_kwargs()

    response = await client.get_async_httpx_client().request(**kwargs)

    return _build_response(client=client, response=response)


async def asyncio(
    *,
    client: Union[AuthenticatedClient, Client],
) -> Optional[ReadyResponse]:
    """Whether this node can serve traffic right now

     Always unauthenticated, independent of Prometheus/Grafana/Alloy — same rationale as /health.
    Distinct from /health: /health reports capacity (never 503s standalone below 100% pool fill); /ready
    answers only 'should a load balancer send traffic here right now.' Standalone recovery
    (WAL/snapshot/event-log replay) completes before the HTTP listener ever binds, so there is no post-
    bind 'still starting up' window to report here — capacity is the only dimension that applies.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ReadyResponse
    """

    return (
        await asyncio_detailed(
            client=client,
        )
    ).parsed
